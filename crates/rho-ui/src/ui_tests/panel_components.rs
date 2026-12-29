//! The components of a custom panel's `rho-ui`: how they look beside Kit's
//! controls, and what they do.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    checkbox::Checkbox,
    input::{Input, InputState, Textarea, TextareaState},
    select::{Select, SelectState},
    switch::Switch,
    tab::{Tab, TabBar},
    v_flex, Disableable as _, IndexPath, StyledExt as _,
};
use gpui_kit::{
    div, AnyElement, AnyWindowHandle, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, Styled as _,
};
use rho_ui_core::panel::PanelCall;
use serde_json::{json, Value};

use super::{
    custom_panel::{alone, drawn, open},
    *,
};
use crate::{
    design::{Notice, Tone},
    segmented,
};

/// A control of each kind, one under the other.
const VIEW: &str = r#"
import { Button, Checkbox, Field, Notice, Panel, Segmented, Select, Switch, Tabs } from "rho-ui";
const no = () => {};
export default () => (
  <Panel>
    <Tabs choices={["Builds", "Settings"]} value="Builds" onChange={no} />
    <Button look="primary" label="Primary" onPress={no} />
    <Button look="primary" label="Primary" disabled onPress={no} />
    <Button icon="plus" label="Outline" onPress={no} />
    <Button label="Outline" disabled onPress={no} />
    <Button look="ghost" label="Ghost" onPress={no} />
    <Button look="ghost" icon="trash" name="Delete" onPress={no} />
    <Button look="danger" icon="trash" label="Danger" onPress={no} />
    <Checkbox label="Off" checked={false} onChange={no} />
    <Checkbox label="On" checked onChange={no} />
    <Checkbox label="Off" checked={false} disabled onChange={no} />
    <Checkbox label="On" checked disabled onChange={no} />
    <Switch label="Off" checked={false} onChange={no} />
    <Switch label="On" checked onChange={no} />
    <Switch label="On" checked disabled onChange={no} />
    <Segmented choices={["All", "Failed"]} value="All" onChange={no} />
    <Field label="Name" value="nightly" onChange={no} />
    <Field label="Empty" value="" placeholder="Anything" onChange={no} />
    <Field label="Off" value="nightly" disabled onChange={no} />
    <Field label="Notes" lines={3} value="One" onChange={no} />
    <Select label="Branch" choices={["main", "next"]} value="main" onChange={no} />
    <Notice tone="danger" onClose={no}>It failed.</Notice>
    <Notice tone="warning">It may fail.</Notice>
  </Panel>
);
"#;

/// The same, from Kit and Rho UI.
struct Twin {
    /// The controls of the last frame.
    names: Vec<&'static str>,
    name: Entity<InputState>,
    empty: Entity<InputState>,
    off: Entity<InputState>,
    notes: Entity<TextareaState>,
    branch: Entity<SelectState<Vec<SharedString>>>,
}

impl Twin {
    fn new(window: &mut Window, cx: &mut Context<'_, Self>) -> Self {
        let first = Some(IndexPath::default());
        let branches = vec!["main".into(), "next".into()];
        Self {
            names: Vec::new(),
            name: cx.new(|cx| InputState::new(window, cx).default_value("nightly")),
            empty: cx.new(|cx| InputState::new(window, cx).placeholder("Anything")),
            off: cx.new(|cx| InputState::new(window, cx).default_value("nightly")),
            notes: cx.new(|cx| TextareaState::new(window, cx).rows(3).default_value("One")),
            branch: cx.new(|cx| SelectState::new(branches, first, window, cx)),
        }
    }

    /// Each control by a name for the test's words, in the view's order.
    fn controls(&self, window: &mut Window, cx: &mut App) -> Vec<(&'static str, AnyElement)> {
        let items = ["All", "Failed"].map(|label| {
            let pick = Some(|_: &gpui_kit::ClickEvent, _: &mut Window, _: &mut App| {});
            segmented::item(label, label, (label, "All"), pick, window, cx)
        });
        let field = |label: &'static str, control: AnyElement| {
            v_flex()
                .w_full()
                .gap_1()
                .child(div().text_sm().font_medium().child(label))
                .child(control)
                .into_any_element()
        };
        let mut all = buttons();
        all.extend([
            (
                "checkbox",
                Checkbox::new("h").label("Off").into_any_element(),
            ),
            (
                "checked checkbox",
                Checkbox::new("i")
                    .label("On")
                    .checked(true)
                    .into_any_element(),
            ),
            (
                "disabled checkbox",
                Checkbox::new("p")
                    .label("Off")
                    .disabled(true)
                    .into_any_element(),
            ),
            (
                "checked disabled checkbox",
                Checkbox::new("q")
                    .label("On")
                    .checked(true)
                    .disabled(true)
                    .into_any_element(),
            ),
            ("switch", Switch::new("j").label("Off").into_any_element()),
            (
                "switch that is on",
                Switch::new("k")
                    .label("On")
                    .checked(true)
                    .into_any_element(),
            ),
            (
                "disabled switch",
                Switch::new("r")
                    .label("On")
                    .checked(true)
                    .disabled(true)
                    .into_any_element(),
            ),
            (
                "segmented",
                segmented::group("l", "State", items).into_any_element(),
            ),
            (
                "field",
                field("Name", Input::new(&self.name).into_any_element()),
            ),
            (
                "empty field",
                field("Empty", Input::new(&self.empty).into_any_element()),
            ),
            (
                "disabled field",
                field(
                    "Off",
                    Input::new(&self.off).disabled(true).into_any_element(),
                ),
            ),
            (
                "long field",
                field("Notes", Textarea::new(&self.notes).into_any_element()),
            ),
            (
                "select",
                field("Branch", Select::new(&self.branch).into_any_element()),
            ),
            (
                "notice",
                Notice::new("m", Tone::Error, "It failed.")
                    .close(Button::new("n"))
                    .into_any_element(),
            ),
            (
                "warning",
                Notice::new("o", Tone::Warning, "It may fail.").into_any_element(),
            ),
        ]);
        all
    }
}

fn buttons() -> Vec<(&'static str, AnyElement)> {
    let button = |id: &'static str| Button::new(id);
    vec![
        (
            "primary button",
            button("a").primary().label("Primary").into_any_element(),
        ),
        (
            "disabled primary button",
            button("b")
                .primary()
                .label("Primary")
                .disabled(true)
                .into_any_element(),
        ),
        (
            "outline button",
            button("c")
                .outline()
                .icon(Lucide::Plus)
                .label("Outline")
                .into_any_element(),
        ),
        (
            "disabled outline button",
            button("d")
                .outline()
                .label("Outline")
                .disabled(true)
                .into_any_element(),
        ),
        (
            "ghost button",
            button("e").ghost().label("Ghost").into_any_element(),
        ),
        (
            "icon button",
            button("f").ghost().icon(Lucide::Trash).into_any_element(),
        ),
        (
            "danger button",
            button("g")
                .danger()
                .icon(Lucide::Trash)
                .label("Danger")
                .into_any_element(),
        ),
    ]
}

impl Render for Twin {
    fn render(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let tabs = TabBar::new("bar").underline().selected_index(0);
        let tabs = tabs.children(["Builds", "Settings"].map(|label| Tab::new().label(label)));
        let controls = self.controls(window, cx);
        let names = controls.iter().map(|(name, _)| *name);
        self.names = std::iter::once("tabs").chain(names).collect();
        let theme = cx.theme();
        v_flex()
            .size_full()
            // As `panel-view`.
            .pt_0p5()
            .bg(theme.background)
            .text_color(theme.foreground)
            .font_family(theme.font_family.clone())
            .child(
                div()
                    .px_3()
                    .pt_1()
                    .child(div().id("tabs").test_support().child(tabs)),
            )
            .child(
                v_flex()
                    .px_3()
                    .py_2()
                    .gap_2()
                    .items_start()
                    .children(controls.into_iter().map(|(name, control)| {
                        div().id(name).test_support().w_full().flex().child(control)
                    })),
            )
    }
}

/// Kit's controls in a window as large as `room`.
fn open_twin(ui: &mut Harness, room: gpui_kit::Size<Pixels>) -> (AnyWindowHandle, Entity<Twin>) {
    let opening = ui.cx.update(|cx| {
        gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds {
                    origin: gpui_kit::Point::default(),
                    size: room,
                })),
                focus: false,
                show: false,
                ..Default::default()
            },
            cx,
            |window, cx| cx.new(|cx| Twin::new(window, cx)),
        )
    });
    let opened = ui.cx.foreground_executor().block_test(opening);
    opened.expect("open Kit's window")
}

/// How much of what is drawn of a control may look other than Kit's: a share
/// of its pixels. All that are right have none; a checkbox without its round
/// corners has 3 %.
const SHARE: f64 = 0.02;
/// How much further down the last control may stand, in device pixels: up to
/// one for each line of text above it.
const LOWER: u32 = 10;
/// How far a color may be off, of 255. Fills are the same to 1.
const OFF: u8 = 8;

/// The controls in `VIEW` look like Kit's, or Rho UI's own where Kit has none:
/// as large, in the same place, with the same colors, in both themes.
#[test]
fn a_panels_components_look_like_kits() {
    alone(|| {
        let (mut ui, _) = open("panel-components", VIEW, Ok(json!({})));
        scale_window(&mut ui, 100, (1200., 1200.));
        ui.wait_until("the view", |window, _, _| is_visible(window, "panel-view"));
        drawn(&mut ui);
        let panel = ui
            .cx
            .update_window(ui.window, |_, window, _| window.find("panel-view").bounds())
            .expect("window is open");
        let twin = open_twin(&mut ui, panel.size);
        for (appearance, name) in [(Appearance::Light, "light"), (Appearance::Dark, "dark")] {
            ui.cx.update(|cx| {
                let mut settings = cx.global::<Settings>().clone();
                settings.appearance = appearance;
                settings.apply(cx);
            });
            // nsh draws the new theme once its thread has it, and the
            // controls fade to it.
            ui.poll(
                WAIT,
                "the theme's background",
                |ui| {
                    ui.cx.advance_clock(Duration::from_millis(50));
                    ui.frame();
                    same(corner(ui, ui.window), corner(ui, twin.0))
                },
                Harness::labels_seen,
            );
            drawn(&mut ui);
            let wrong = differences(&mut ui, &twin, panel, name);
            assert!(
                wrong.is_empty(),
                "{name}, unlike Kit's: {}",
                wrong.join(", ")
            );
        }
    });
}

/// Escape closes a dialog from its field, which nsh's desktop would only take
/// the focus from.
#[test]
fn escape_in_a_field_closes_its_dialog() {
    let view = "import { act, Button, Dialog, Field, Panel, signal } from \"rho-ui\";
        const open = signal(false);
        export default () => <Panel>
            <Button label=\"Open\" onPress={() => { open.set(true); act(\"open\"); }} />
            <Dialog open={open()} title=\"New\" onClose={() => { open.set(false); act(\"shut\"); }}>
                <Field label=\"Title\" value=\"\" onChange={() => {}} />
            </Dialog>
        </Panel>;";
    alone(|| {
        let (mut ui, program) = open("panel-escape", view, Ok(json!({})));
        ui.wait_until("the view", |window, _, _| is_visible(window, "panel-view"));
        drawn(&mut ui);
        let asked = |name: &str| {
            let asked = Rc::clone(&program.asked);
            let name = name.to_owned();
            move |_: &Window, _: &App, _: &RhoApp| {
                let acts = |call: &PanelCall| matches!(call, PanelCall::Act { name: act, .. } if *act == name);
                asked.borrow().iter().any(acts)
            }
        };
        let button = gpui_kit::point(px(30.), px(24.));
        ui.act(|window, cx| {
            window.click_with_options(
                "panel-view",
                ClickOptions::default().with_offset(button),
                cx,
            );
        });
        ui.wait_until("the dialog", asked("open"));
        drawn(&mut ui);
        ui.act(|window, cx| window.press("escape", cx));
        ui.wait_until("the dialog to close", asked("shut"));
    });
}

/// A control whose action runs is busy still when it was out of view or drawn
/// anew, so that nothing is sent twice. Its label may have changed before.
#[test]
fn a_control_that_was_out_of_view_is_busy_still() {
    let view = "import { act, Button, List, Panel, signal, Toolbar } from \"rho-ui\";
        const shown = signal(true);
        const presses = signal(0);
        const frees = signal(0);
        const press = (name) => {
            act(name);
            presses.set(presses() + 1);
            shown.set(false);
            setTimeout(() => shown.set(true), 100);
            setTimeout(() => act(\"back\"), 200);
            return new Promise(() => {});
        };
        export default () => <Panel>
            {[presses()].map(() => <Toolbar>
                <Button label=\"Barred\" onPress={() => press(\"barred\")} />
            </Toolbar>)}
            <Button label=\"Free\" onPress={() => { frees.set(frees() + 1); act(\"free\"); }} />
            {shown() && <Button label={`Alone ${frees()}`} onPress={() => press(\"alone\")} />}
            {shown() && <List items={[{ id: 1 }]} empty=\"None\">
                {() => <Button label=\"Listed\" onPress={() => press(\"listed\")} />}
            </List>}
        </Panel>;";
    alone(|| {
        let (mut ui, program) = open("panel-busy", view, Ok(json!({})));
        ui.wait_until("the view", |window, _, _| is_visible(window, "panel-view"));
        drawn(&mut ui);
        let count = |name: &str| {
            let acts =
                |call: &&PanelCall| matches!(call, PanelCall::Act { name: act, .. } if act == name);
            program.asked.borrow().iter().filter(acts).count()
        };
        let click = |ui: &mut Harness, down: f32| {
            let at = ClickOptions::default().with_offset(gpui_kit::point(px(30.), px(down)));
            ui.act(|window, cx| window.click_with_options("panel-view", at, cx));
        };
        // Presses the button so far `down`, and waits for the act `said`.
        let press = |ui: &mut Harness, down: f32, said: &str| {
            let before = count(said);
            click(ui, down);
            let heard = |ui: &mut Harness| {
                // The view's timers go by this clock.
                ui.cx.advance_clock(Duration::from_millis(50));
                ui.frame();
                count(said) > before
            };
            ui.poll(WAIT, said, heard, Harness::labels_seen);
        };
        for (name, down) in [("barred", 24.), ("alone", 104.), ("listed", 144.)] {
            press(&mut ui, down, "back");
            click(&mut ui, down);
            // Heard after the one before it.
            press(&mut ui, 64., "free");
            assert_eq!(count(name), 1, "{name} was sent again");
        }
    });
}

/// What stands behind a condition is made once while that holds, however often
/// what it reads changes, and follows what it reads itself.
#[test]
fn what_stands_behind_a_condition_stays_while_it_holds() {
    let view = r#"import { act, List, Panel, Row, signal, Text, Toolbar } from "rho-ui";
        const program = signal({ count: 0, ready: true, item: { name: "one" } });
        const made = {};
        const Part = (props) => {
            made[props.name] = (made[props.name] ?? 0) + 1;
            return <Text>{props.name}</Text>;
        };
        const ready = () => program().ready;
        const many = () => program().count >= 0;
        const Returned = () => { return ready() ? <Part name="returned" /> : null; };
        const Arrow = () => ready() && <Part name="arrow" />;
        const said = [];
        const Item = (props) => <Text>{say(props.name)}</Text>;
        const say = (name) => { if (said.at(-1) !== name) said.push(name); return name; };
        export default () => <Panel>
            <Toolbar end={ready() && <Part name="prop" />} />
            {ready() && <Part name="child" />}
            <>{ready() && <Part name="fragment" />}</>
            {ready() && many() && <Part name="chained" />}
            {(ready() && (many() && (<Part name="brackets" />)))}
            {!ready() ? null : <Part name="null" />}
            {!many() ? "words" : ready() ? <Part name="ternary" /> : <Text>No</Text>}
            {ready() /* not && */ && /* nor ? */ called()}
            {ready() && <>{many() ? <Part name="nested" /> : "words"}</>}
            <Returned /><Arrow />
            {program().item && <Item name={program().item.name} />}
            {ready() ? "" : act("gone", said)}
            <Row title="Row" end={ready() && <Part name="row" />} />
            <List items={[{ id: 1 }]}>{() => ready() ? <Part name="list" /> : <Row title="No" />}</List>
        </Panel>;
        const called = () => <Part name="called" />;
        const steps = [
            { count: 1 }, { count: 2 }, { item: { name: "two" } }, { item: null }, { count: 3 },
        ];
        steps.forEach((step, at) => setTimeout(() => program.set({ ...program(), ...step }), 100 * (at + 1)));
        const kept = signal(null);
        const keep = () => ready() && kept.set(<Text>Not drawn here</Text>);
        keep();
        setTimeout(() => { act("made", made); act("kept", !!kept()); program.set({ ...program(), ready: false }); }, 700);"#;
    alone(|| {
        let (mut ui, program) = open("panel-conditions", view, Ok(json!({})));
        let act = |name: &str| {
            program.asked.borrow().iter().find_map(|call| match call {
                PanelCall::Act { name: act, args } if act == name => Some(args.clone()),
                _ => None,
            })
        };
        let done = |ui: &mut Harness| {
            ui.cx.advance_clock(Duration::from_millis(50));
            ui.frame();
            act("gone").is_some()
        };
        ui.poll(WAIT, "the condition to end", done, Harness::labels_seen);
        let once = [
            "prop", "child", "fragment", "chained", "brackets", "null", "ternary", "called",
            "nested", "returned", "arrow", "row", "list",
        ];
        let once: Value = once.map(|name| (name, 1)).into_iter().collect();
        assert_eq!(act("made"), Some(once));
        assert_eq!(
            act("kept"),
            Some(json!(true)),
            "what draws nothing still runs"
        );
        assert_eq!(act("gone"), Some(json!(["one", "two"])));
        assert!(
            ui.label("panel-failed").is_none(),
            "{:?}",
            ui.label("panel-failed")
        );
    });
}

/// A part behind a condition follows the value it is given, also while an action
/// of its own still runs. One that remembers the value it was made with, as a
/// form does, is made anew for another in an `Each`, but not as data comes in.
#[test]
fn a_part_follows_its_value_or_is_made_anew_for_it() {
    let view = r#"import { act, computed, Each, If, Panel, signal, Text } from "rho-ui";
        const picked = signal({ id: 1, name: "one" });
        const seen = { ternary: [], and: [], each: [] };
        const late = [];
        const Reader = (props) => {
            const name = computed(() => props.file.name);
            setTimeout(() => {
                late.push(props.file?.name ?? "gone");
                if (late.length === 4) tell();
            }, 350);
            return <Text>{(seen[props.kind].push(name()), name())}</Text>;
        };
        const Edit = (props) => {
            seen.each.push(props.item.name);
            return <Text>{props.item.name}</Text>;
        };
        let forms = 0;
        const Form = () => (forms++, <Text>Form</Text>);
        const form = () => <If when={picked() || true}><Form /></If>;
        export default () => <Panel>
            {(start(), null)}
            {picked() ? <Reader kind="ternary" file={picked()} /> : null}
            {picked() && <Reader kind="and" file={picked()} />}
            <Each of={picked() ? [picked()] : []} key={(item) => item.id}>{(item) => <Edit item={item()} />}</Each>
            {form()}
        </Panel>;
        const steps = [
            { id: 1, name: "one" }, { id: 2, name: "two" }, null, { id: 1, name: "one" },
        ];
        const start = () => steps.forEach((step, at) => setTimeout(() => picked.set(step), 100 * (at + 1)));
        const tell = () => {
            for (const kind of ["ternary", "and"]) seen[kind] = seen[kind].filter((name, at, all) => name !== all[at - 1]);
            act("seen", { ...seen, late, forms });
        };"#;
    alone(|| {
        let (mut ui, program) = open("panel-values", view, Ok(json!({})));
        let seen = || {
            program.asked.borrow().iter().find_map(|call| match call {
                PanelCall::Act { name, args } if name == "seen" => Some(args.clone()),
                _ => None,
            })
        };
        let done = |ui: &mut Harness| {
            ui.cx.advance_clock(Duration::from_millis(50));
            ui.frame();
            seen().is_some()
        };
        ui.poll(WAIT, "what was seen", done, Harness::labels_seen);
        let names = json!(["one", "two", "one"]);
        assert_eq!(
            seen(),
            Some(json!({
                "ternary": names, "and": names, "each": names,
                "late": ["gone", "gone", "one", "one"], "forms": 1,
            }))
        );
        assert_eq!(ui.label("panel-failed"), None);
    });
}

/// A view can ask whether a function or a prop of its own gave anything to
/// draw.
#[test]
fn a_view_can_draw_something_else_for_nothing() {
    let view = r#"import { act, Panel, signal, Text } from "rho-ui";
        const failed = signal(false);
        const said = () => failed() && <Text>It failed.</Text>;
        const Other = () => <Text>{(act("other"), "All is well.")}</Text>;
        const Card = (props) => <>{props.note ? <Text>Note</Text> : <Text>{(act("bare"), "Bare")}</Text>}</>;
        export default () => <Panel>
            {said() || <Other />}
            <Card note={failed() && <Text>It failed.</Text>} />
        </Panel>;"#;
    alone(|| {
        let (mut ui, program) = open("panel-nothing", view, Ok(json!({})));
        for part in ["other", "bare"] {
            let drawn =
                move |call: &PanelCall| matches!(call, PanelCall::Act { name, .. } if name == part);
            let asked = Rc::clone(&program.asked);
            ui.wait_until(part, move |_, _, _| asked.borrow().iter().any(drawn));
        }
    });
}

/// The key that sends in a panel's field does so once, however often it is
/// pressed, and Shift+Enter starts a line, or Enter where another key sends.
#[test]
fn enter_in_a_field_sends_once() {
    let view = "import { act, Button, Field, Panel, signal } from \"rho-ui\";
        const text = signal(\"\");
        const send = () => { act(\"send\", text()); return new Promise(() => {}); };
        export default () => <Panel>
            <Button label=\"Free\" onPress={() => { act(\"free\"); }} />
            <Field label=\"Reply\" lines={3} value={text()}
                onChange={(typed) => { text.set(typed); act(\"typed\", typed); }} onSubmit={send} />
        </Panel>;";
    alone(|| {
        let (mut ui, program) = open("panel-enter", view, Ok(json!({})));
        ui.wait_until("the view", |window, _, _| is_visible(window, "panel-view"));
        drawn(&mut ui);
        let asked = |name: &str| {
            let calls = program.asked.borrow();
            let named = calls.iter().filter_map(|call| match call {
                PanelCall::Act { name: act, args } if act == name => Some(args.clone()),
                _ => None,
            });
            named.collect::<Vec<_>>()
        };
        let until = |ui: &mut Harness, what: &str, ready: &dyn Fn() -> bool| {
            ui.poll(
                WAIT,
                what,
                |ui| {
                    ui.frame();
                    ready()
                },
                Harness::labels_seen,
            );
        };
        ui.act(|window, cx| {
            let field = ClickOptions::default().with_offset(gpui_kit::point(px(60.), px(100.)));
            window.click_with_options("panel-view", field, cx);
        });
        drawn(&mut ui);
        // Nothing to send yet.
        ui.act(|window, cx| window.press("enter", cx));
        let types = |ui: &mut Harness, keys: &[(&str, &str)]| {
            for (key, typed) in keys {
                ui.act(|window, cx| window.press(key, cx));
                until(ui, key, &|| asked("typed").last() == Some(&json!(typed)));
            }
        };
        types(
            &mut ui,
            &[("a", "a"), ("shift-enter", "a\n"), ("b", "a\nb")],
        );
        // A phone's keyboard has no Shift+Enter: there, as in Rho UI's own
        // message box, a line takes this setting.
        ui.cx.update(|cx| {
            let mut settings = cx.global::<Settings>().clone();
            settings.send_key = SendKey::ModEnter;
            settings.apply(cx);
        });
        drawn(&mut ui);
        types(&mut ui, &[("enter", "a\nb\n"), ("c", "a\nb\nc")]);
        ui.act(|window, cx| window.press("secondary-enter", cx));
        until(&mut ui, "the text to be sent", &|| {
            !asked("send").is_empty()
        });
        ui.act(|window, cx| {
            window.press("secondary-enter", cx);
            let free = ClickOptions::default().with_offset(gpui_kit::point(px(30.), px(24.)));
            window.click_with_options("panel-view", free, cx);
        });
        // Heard after the Enter before it.
        until(&mut ui, "the press", &|| !asked("free").is_empty());
        assert_eq!(asked("send"), [json!("a\nb\nc")]);
    });
}

/// The color in `window`'s bottom right corner, which the panel fills.
fn corner(ui: &mut Harness, window: AnyWindowHandle) -> [u8; 4] {
    let shown = ui
        .cx
        .capture_screenshot(window)
        .expect("the window renders offscreen");
    shown.get_pixel(shown.width() - 3, shown.height() - 3).0
}

/// The controls that look other than Kit's, and by how much.
fn differences(
    ui: &mut Harness,
    (window, twin): &(AnyWindowHandle, Entity<Twin>),
    panel: Bounds<Pixels>,
    name: &str,
) -> Vec<String> {
    let ours = image::open(ui.save_shot(name))
        .expect("the picture just saved")
        .to_rgba8();
    let kits = ui
        .cx
        .capture_screenshot(*window)
        .expect("the window renders offscreen");
    let _ = kits.save(Path::new(env!("CARGO_MANIFEST_DIR")).join(format!(
        "../../target/ui-shots/panel-components-{name}-kit.png"
    )));
    let (scale, rows) = ui
        .cx
        .update_window(*window, |_, window, cx| {
            let rows = twin.read(cx).names.iter();
            let rows = rows.map(|name| (*name, window.find(*name).bounds()));
            (window.scale_factor(), rows.collect::<Vec<_>>())
        })
        .expect("Kit's window is open");
    // The first pixel at or past `at`.
    let device = |at: Pixels| {
        let pixels = 0..ours.width().max(ours.height());
        let at = f64::from(at) * f64::from(scale) - 0.5;
        pixels
            .into_iter()
            .find(|pixel| f64::from(*pixel) >= at)
            .unwrap_or(0)
    };
    let (left, top) = (device(panel.left()), device(panel.top()));
    let blank = kits.get_pixel(0, 0).0;
    // nsh makes a line of text a whole number of pixels high, which Kit
    // doesn't, so a control may stand a little further down than the last.
    let mut lower = 0;
    let mut wrong = Vec::new();
    for (name, at) in rows {
        let (columns, lines) = (
            device(at.left())..device(at.right()),
            device(at.top())..device(at.bottom()),
        );
        let share = |lower: u32| {
            let our = |x: u32, y: u32| ours.get_pixel(left + x, top + y + lower).0;
            let kit = |x: u32, y: u32| kits.get_pixel(x, y).0;
            let (mut other, mut drawn) = (0_u32, 0_u32);
            for y in lines.clone() {
                for x in columns.clone() {
                    let (a, b) = (our(x, y), kit(x, y));
                    drawn += u32::from(!same(a, blank) || !same(b, blank));
                    let right = same(a, b) || (among(a, kit, x, y) && among(b, our, x, y));
                    other += u32::from(!right);
                }
            }
            f64::from(other) / f64::from(drawn.max(1))
        };
        let shares = (lower..lower + 3).map(|lower| (share(lower), lower));
        let least = shares.min_by(|a, b| a.0.total_cmp(&b.0));
        let (share, at) = least.expect("three places");
        lower = at;
        if share > SHARE {
            wrong.push(format!("{name}: {:.1} % of its pixels", share * 100.));
        }
    }
    if lower > LOWER {
        wrong.push(format!("the last control: {lower} pixels too low"));
    }
    wrong
}

fn same(a: [u8; 4], b: [u8; 4]) -> bool {
    a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= OFF)
}

/// Whether `color` is between those of `picture` right around `x` and `y`:
/// the two smooth their edges differently.
fn among(color: [u8; 4], picture: impl Fn(u32, u32) -> [u8; 4], x: u32, y: u32) -> bool {
    let near = (y - 1..=y + 1).flat_map(|y| (x - 1..=x + 1).map(move |x| (x, y)));
    let near: Vec<_> = near.map(|(x, y)| picture(x, y)).collect();
    color.iter().enumerate().all(|(part, color)| {
        let parts = || near.iter().map(|near| near[part]);
        let (least, most) = (parts().min(), parts().max());
        least.is_some_and(|least| color.saturating_add(OFF) >= least)
            && most.is_some_and(|most| color.saturating_sub(OFF) <= most)
    })
}
