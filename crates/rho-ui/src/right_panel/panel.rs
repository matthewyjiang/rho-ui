//! A custom panel's surface: the view its author wrote, drawn by the code of
//! its `view.tsx`, which runs in [`Script`]. That has one form in the desktop
//! app and one in a page; what it says, and the notices over it, are here.

#[cfg_attr(target_family = "wasm", path = "panel/web.rs")]
#[cfg_attr(not(target_family = "wasm"), path = "panel/desktop.rs")]
mod script;

use std::{cell::RefCell, rc::Rc};

use futures::{
    channel::mpsc::{unbounded, UnboundedReceiver},
    future::LocalBoxFuture,
    stream::{poll_fn, FuturesUnordered},
    FutureExt as _, StreamExt as _,
};
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::Button, scroll::ScrollableElement as _, spinner::Spinner, v_flex, ActiveTheme as _,
    Colorize as _, Icon, Sizable as _,
};
use gpui_kit::{
    div, AnyElement, App, AppContext as _, ClipboardItem, Context, Entity, Hsla,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, Rgba, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Task, Window,
};
use rho_ui_core::panel::PanelCode;
use serde::Deserialize;
use serde_json::{json, Value};

use self::script::{Reply, Script};
use super::{
    message, message_with_action,
    tabs::{Tab, TabSet},
    RightPanel, Surface,
};
use crate::{
    design::{space, Notice, Tone, FINGER, TOOL},
    desktop::{hand, Handed},
    panels::{Kept, Panel, Panels, View},
    settings::{SendKey, Settings},
    sidebar::{SidebarEvent, SidebarView},
    window_fit::Room,
};

/// Runs a panel's view with Rho UI's own code.
const ENTRY: &str =
    "import View from \"view\";\nimport { start } from \"rho-ui/core\";\nstart(View);\n";

/// What the code says.
enum Heard {
    /// It asks for something. Dropped unanswered, that fails there.
    Ask(Call, Reply),
    /// An error in it that nobody caught.
    Failed(String),
    /// It didn't start, or it stopped for good: why.
    Ended(String),
}

/// The names of a [`Call`].
#[cfg(not(target_family = "wasm"))]
const CALLS: &[&str] = &[
    "act",
    "read",
    "save",
    "highlight",
    "icon",
    "open",
    "copy",
    "session",
    "failed",
    "drawn",
];

/// A `host.call` of the code's, or a `host.post`.
#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Call {
    /// Its program does what this names.
    Act { name: String, args: Value },
    /// Its program tells the details this names.
    Read { name: String, args: Value },
    /// Keeps `args` as what the user chose for `name`.
    Save { name: String, args: Value },
    /// The colors of `code`.
    Highlight { language: String, code: String },
    /// The drawing of an icon.
    Icon(String),
    /// Opens a link. A page does this and the next itself (`web/panels.js`).
    Open(String),
    /// Puts text on the clipboard.
    Copy(String),
    /// Opens a session, of the machine Rho UI calls that or of its own.
    Session { id: String, machine: Option<String> },
    /// Says an error that nobody caught.
    Failed(String),
    /// It has drawn its first data.
    Drawn,
    /// The user presses or types something in it. Only a page says so: in the
    /// desktop app the window hears it.
    Used,
}

impl Heard {
    /// The code called `name` with `data`. Nothing if that is no [`Call`].
    fn call(name: &str, data: &Value, answer: Reply) -> Option<Self> {
        match serde_json::from_value(json!({ name: data })) {
            Ok(call) => Some(Self::Ask(call, answer)),
            Err(why) => {
                answer(Err(format!("{name}: {why}")));
                None
            }
        }
    }
}

/// Rho UI's look, for the code's own controls.
#[derive(Clone, Debug, PartialEq)]
struct Look {
    dark: bool,
    /// How much larger than at the default text size all is drawn.
    scale: f32,
    font: SharedString,
    mono: SharedString,
    /// What the code's "theme" event says.
    theme: Value,
}

/// What the code says, and the task that hears it.
struct Hearing {
    heard: Rc<RefCell<UnboundedReceiver<Heard>>>,
    _task: Task<()>,
}

/// A panel's surface, one for all the sessions that have its tab open.
pub(super) struct PanelSurface {
    panel: Entity<Panel>,
    /// What it opens sessions with.
    sidebar: Entity<SidebarView>,
    /// What runs the code, and what hears it. Made with the first code there
    /// is, and kept.
    script: Option<(Script, Hearing)>,
    /// The code it runs.
    code: Option<Rc<PanelCode>>,
    /// The look it has.
    look: Option<Look>,
    /// The data it has, which it draws once there is some.
    data: Option<Value>,
    /// Whether that shows yet, or an error over it.
    drawn: bool,
    /// The last error in it, until the person closes the notice.
    failed: Option<SharedString>,
    /// Why nothing of it is left to show.
    ended: Option<SharedString>,
    _panel: Subscription,
}

impl PanelSurface {
    pub(super) fn new(
        panel: Entity<Panel>,
        sidebar: Entity<SidebarView>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        let follow = cx.observe_in(&panel, window, |this, _, window, cx| {
            this.follow(window, cx);
        });
        cx.on_app_quit(|this, cx| {
            this.stop(cx);
            async {}
        })
        .detach();
        cx.on_release(Self::stop).detach();
        let mut this = Self {
            panel,
            sidebar,
            script: None,
            code: None,
            look: None,
            data: None,
            drawn: false,
            failed: None,
            ended: None,
            _panel: follow,
        };
        this.follow(window, cx);
        this
    }

    pub(super) fn panel(&self) -> &Entity<Panel> {
        &self.panel
    }

    /// Ends the code, and keeps what it saved last: the task that would hear
    /// that ends too.
    fn stop(&mut self, cx: &mut App) {
        let Some((script, hearing)) = self.script.take() else {
            return;
        };
        script.stop(cx);
        while let Ok(heard) = hearing.heard.borrow_mut().try_recv() {
            if let Heard::Ask(Call::Save { name, args }, _) = heard {
                self.keep(&name, &args, cx);
            }
        }
    }

    /// Keeps `value` as what the user chose for `name`.
    fn keep(&self, name: &str, value: &Value, cx: &App) {
        let panel = self.panel.read(cx).name();
        cx.global::<Kept>().keep(panel, name, value);
    }

    /// Has the script run the code and draw the data the panel has now. After
    /// an edit, what ran stays until there is data for the new code.
    fn follow(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        cx.notify();
        let panel = self.panel.read(cx);
        let data = panel.data().cloned();
        let code = match panel.view() {
            View::Code(code) if self.code.as_ref() != Some(code) => Some(Rc::clone(code)),
            View::Code(_) | View::Loads | View::Failed(_) => None,
        };
        if let Some(code) = code.filter(|_| self.code.is_none() || data.is_some()) {
            let (script, hears) = self.script.take().unwrap_or_else(|| {
                let (say, heard) = unbounded();
                (Script::new(say, window, cx), Self::listen(heard, cx))
            });
            let look = look(window, cx);
            script.run(&code, &look, cx);
            script.send("theme", &look.theme, cx);
            let kept = cx.global::<Kept>().of(self.panel.read(cx).name());
            script.send("saved", &kept, cx);
            self.script = Some((script, hears));
            (self.code, self.look) = (Some(code), Some(look));
            self.drawn = false;
            (self.data, self.failed, self.ended) = (None, None, None);
        }
        if let (Some((script, _)), Some(data)) = (&self.script, data) {
            if self.data.as_ref() != Some(&data) {
                script.send("data", &data, cx);
                self.data = Some(data);
            }
        }
    }

    /// Answers what the code asks for as long as the surface is there. An act
    /// goes on without it ([`Panel::act`]).
    fn listen(heard: UnboundedReceiver<Heard>, cx: &Context<'_, Self>) -> Hearing {
        let heard = Rc::new(RefCell::new(heard));
        let queue = Rc::clone(&heard);
        let task = cx.spawn(async move |this, cx| {
            let mut heard = poll_fn(|cx| queue.borrow_mut().poll_next_unpin(cx)).fuse();
            let mut answers = FuturesUnordered::new();
            loop {
                futures::select! {
                    said = heard.next() => {
                        let Some(said) = said else { return };
                        match this.update(cx, |this, cx| this.hear(said, cx)) {
                            Ok(answer) => answers.extend(answer),
                            Err(_) => return,
                        }
                    }
                    () = answers.select_next_some() => {}
                }
            }
        });
        Hearing { heard, _task: task }
    }

    fn hear(
        &mut self,
        heard: Heard,
        cx: &mut Context<'_, Self>,
    ) -> Option<LocalBoxFuture<'static, ()>> {
        let (call, answer) = match heard {
            Heard::Ask(call, answer) => (call, answer),
            Heard::Failed(why) => {
                self.fail(&why, cx);
                return None;
            }
            Heard::Ended(why) => {
                self.ended = Some(message_of(&why));
                cx.notify();
                return None;
            }
        };
        let answered = match call {
            Call::Act { name, args } => {
                let answered = (self.panel).update(cx, |panel, cx| panel.act(name, args, cx));
                return Some(answered.map(answer).boxed_local());
            }
            Call::Read { name, args } => {
                let answered = self.panel.read(cx).read(name, args, cx);
                return Some(answered.map(answer).boxed_local());
            }
            Call::Save { name, args } => {
                self.keep(&name, &args, cx);
                Ok(Value::Null)
            }
            Call::Highlight { language, code } => {
                Ok(crate::highlight::pieces(&language, &code, cx)
                    .into_iter()
                    .map(|(text, color)| json!([text, color.map(css)]))
                    .collect())
            }
            Call::Icon(name) => drawing(&name, cx).map(Value::String),
            Call::Open(url) => {
                hand(Handed::Page(url), cx);
                Ok(Value::Null)
            }
            Call::Session { id, machine } => {
                let session = id.as_str().into();
                let of = self.panel.read(cx);
                let panel = of.goes_along().then(|| of.name().to_owned());
                (self.sidebar).update(cx, |_, cx| {
                    cx.emit(SidebarEvent::OpenNamed {
                        session,
                        machine,
                        panel,
                    });
                });
                Ok(Value::Null)
            }
            Call::Used => {
                self.sidebar
                    .update(cx, |_, cx| cx.emit(SidebarEvent::PanelUsed));
                Ok(Value::Null)
            }
            Call::Copy(text) => {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                Ok(Value::Null)
            }
            Call::Failed(why) => {
                self.fail(&why, cx);
                Ok(Value::Null)
            }
            Call::Drawn => {
                self.drawn = true;
                cx.notify();
                Ok(Value::Null)
            }
        };
        answer(answered);
        None
    }

    fn fail(&mut self, why: &str, cx: &mut Context<'_, Self>) {
        self.failed = Some(message_of(why));
        self.drawn = true;
        cx.notify();
    }

    /// What is in the view's place, if that can't show.
    fn instead(&self, cx: &Context<'_, Self>) -> Option<AnyElement> {
        let panel = self.panel.read(cx);
        if let View::Failed(why) = panel.view() {
            let code = why.contains('\n').then(|| excerpt(why.clone(), cx));
            return Some(trouble(why, code.unwrap_or_else(|| words(why, None))));
        }
        // New code waits for data, and the old code's end is old news then.
        let waits = matches!(panel.view(), View::Code(code) if self.code.as_ref() != Some(code));
        if let Some(why) = self.ended.as_ref().filter(|_| !waits) {
            let retry = Button::new("panel-retry")
                .outline()
                .with_size(TOOL)
                .label("Retry")
                .on_click(cx.listener(|this, _, window, cx| {
                    this.code = None;
                    this.follow(window, cx);
                }));
            return Some(trouble(why, words(why, Some(retry.into_any_element()))));
        }
        if self.drawn && self.data.is_some() && self.ended.is_none() {
            return None;
        }
        Some(match panel.trouble() {
            Some(why) => trouble(why, words(why, None)),
            None => message("Loading…", Some(Spinner::new().into_any_element())),
        })
    }
}

impl Render for PanelSurface {
    fn render(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        if let Some(instead) = self.instead(cx) {
            return instead;
        }
        let Some((script, _)) = &self.script else {
            return div().into_any_element();
        };
        let look = look(window, cx);
        if self.look.as_ref() != Some(&look) {
            // Its own frame is drawn by now, or it draws none for this.
            cx.defer_in(window, move |this, _, cx| {
                if let Some((script, _)) = &this.script {
                    script.wear(&look, cx);
                    script.send("theme", &look.theme, cx);
                }
                this.look = Some(look);
            });
        }
        let panel = self.panel.read(cx);
        // The one `panel.json` names, for whose tab another stands in.
        let icon = panel.icon().and_then(|name| drawing(name, cx).err());
        let icon = icon.map(|why| Notice::new("panel-icon", Tone::Warning, why));
        let old = panel
            .trouble()
            .map(|why| Notice::new("panel-old", Tone::Warning, why.clone()));
        let failed = self.failed.clone().map(|why| {
            let close = cx.listener(|this: &mut Self, _: &gpui_kit::ClickEvent, _, cx| {
                this.failed = None;
                cx.notify();
            });
            Notice::new("panel-failed", Tone::Error, why)
                .close(Button::new("panel-failed-close").on_click(close))
        });
        let notices: Vec<Notice> = icon.into_iter().chain(old).chain(failed).collect();
        v_flex()
            .size_full()
            .children((!notices.is_empty()).then(|| {
                v_flex()
                    .flex_shrink_0()
                    // Where the panel's own notices are.
                    .px_3()
                    .py_2()
                    .gap(space::PART)
                    .children(notices)
            }))
            .child(
                div()
                    .id("panel-view")
                    .test_support()
                    .flex_1()
                    .min_h_0()
                    // In a page the view is drawn over the header's tooltips,
                    // which reach 1 px below it.
                    .pt_0p5()
                    .child(script.element()),
            )
            .into_any_element()
    }
}

/// The user's panels among the tabs.
impl RightPanel {
    /// Follows the panels: the tabs of one that is gone close.
    pub(super) fn panels_changed(&mut self, cx: &mut Context<'_, Self>) {
        let panels = Panels::all(cx);
        let gone = |tab: &Tab, cx: &App| matches!(tab, Tab::Custom { view, .. } if !panels.contains(view.read(cx).panel()));
        self.close_tabs(gone, cx);
    }

    /// Those without a tab in `set`.
    pub(super) fn unopened(set: &TabSet, cx: &App) -> Vec<Entity<Panel>> {
        let mut panels = Panels::all(cx);
        panels.retain(|panel| !set.tabs.iter().any(|tab| shows(tab, panel, cx)));
        panels
    }

    /// Shows the panel `name`, as the user picked it, opening its tab in the
    /// session on screen if it has none.
    pub(crate) fn pick_panel(
        &mut self,
        name: &str,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.change_tabs(window, cx, |this, window, cx| {
            let mut panels = Panels::all(cx).into_iter();
            let panel = panels.find(|panel| panel.read(cx).name() == name)?;
            let mut tabs = this.set_mut()?.tabs.iter();
            let key = if let Some(tab) = tabs.find(|tab| shows(tab, &panel, cx)) {
                tab.key()
            } else {
                // The sessions share its view.
                let mut tabs = this.sets.values().flat_map(|set| &set.tabs);
                let running = tabs.find_map(|tab| match tab {
                    Tab::Custom { view, .. } if view.read(cx).panel() == &panel => {
                        Some(view.clone())
                    }
                    _ => None,
                });
                let view = running.unwrap_or_else(|| {
                    let sidebar = this.sidebar.clone();
                    cx.new(|cx| PanelSurface::new(panel.clone(), sidebar, window, cx))
                });
                let redraw = cx.observe(&panel, |_, _, cx| cx.notify());
                let set = this.set_mut()?;
                let key = set.next_key(Surface::Custom);
                set.push(Tab::Custom {
                    number: key.number,
                    view,
                    _redraw: redraw,
                });
                key
            };
            this.show(key, cx);
            Some(key)
        });
    }
}

/// Whether `tab` is `panel`'s.
fn shows(tab: &Tab, panel: &Entity<Panel>, cx: &App) -> bool {
    matches!(tab, Tab::Custom { view, .. } if view.read(cx).panel() == panel)
}

/// The icon `panel` names, if Rho UI has it.
pub(super) fn panel_icon(panel: &Panel, cx: &App) -> Icon {
    let path = panel.icon().map(path);
    let there = |path: &String| matches!(cx.asset_source().load(path), Ok(Some(_)));
    match path.filter(there) {
        Some(path) => Icon::empty().path(path),
        None => Icon::new(Surface::Custom.icon()),
    }
}

/// What an error says, without its stack, which is of compiled code. One the
/// author threw, or their program's, is in its own words alone.
fn message_of(error: &str) -> SharedString {
    // nsh's words, of its own limits, before the engine's.
    if error.starts_with("the script was interrupted: ") {
        return "The panel's code ran too long and was stopped. It may have an endless loop."
            .into();
    }
    if error.starts_with("the script ran out of memory ") {
        return "The panel's code ran out of memory and was stopped.".into();
    }
    let text = error.split("\n    at ").next().unwrap_or(error);
    let text = text.strip_prefix("Error: ").unwrap_or(text);
    text.trim_end().to_owned().into()
}

/// Some of the code, with the error in it marked.
fn excerpt(code: SharedString, cx: &App) -> AnyElement {
    div()
        .size_full()
        .overflow_scrollbar()
        .child(
            div()
                .p_4()
                .text_sm()
                .font_family(cx.theme().mono_font_family.clone())
                .whitespace_nowrap()
                .child(code),
        )
        .into_any_element()
}

/// `why` in words, which may be many, with `retry` under it.
fn words(why: &SharedString, retry: Option<AnyElement>) -> AnyElement {
    let words = message_with_action(why.clone(), None, retry);
    div()
        .size_full()
        .overflow_y_scrollbar()
        .child(v_flex().min_h_full().child(words))
        .into_any_element()
}

/// `why` there is no view, in its place, as `body` shows it.
fn trouble(why: &SharedString, body: AnyElement) -> AnyElement {
    div()
        .id("panel-trouble")
        .aria_label(why.clone())
        .test_support()
        .size_full()
        .child(body)
        .into_any_element()
}

/// The SVG of Rho UI's icon `name`.
fn drawing(name: &str, cx: &App) -> Result<String, String> {
    let svg = cx.asset_source().load(&path(name)).ok().flatten();
    let svg = svg.ok_or_else(|| format!("Rho UI has no icon \"{name}\"."))?;
    Ok(String::from_utf8_lossy(&svg).into_owned())
}

/// Where the app's assets have the icon `name`.
pub(super) fn path(name: &str) -> String {
    format!("icons/{name}.svg")
}

/// `color` as CSS has it.
fn css(color: Hsla) -> String {
    let Rgba { r, g, b, a } = color.into();
    let [r, g, b] = [r, g, b].map(|part| (part * 255.).round());
    format!("rgba({r}, {g}, {b}, {a:.4})")
}

/// Rho UI's look as nsh's theme tokens: what Kit computes for each state of
/// its controls, by the names the components' classes use. nsh scales every
/// length, so those that Kit keeps as they are get divided by the scale.
fn look(window: &Window, cx: &App) -> Look {
    let theme = cx.theme();
    let dark = theme.mode.is_dark();
    let scale = f32::from(window.rem_size()) / 16.;
    let clear = theme.transparent;
    let fixed = |pixels: f32| format!("{}px", pixels / scale);
    // As Kit's ghost button is.
    let hovered = if dark {
        theme.accent.opacity(0.5)
    } else {
        theme.accent
    };
    let colors: serde_json::Map<String, Value> = [
        ("background", theme.background),
        ("foreground", theme.foreground),
        ("popover", theme.popover),
        ("popover-foreground", theme.popover_foreground),
        ("popover-ring", theme.foreground.alpha(0.1)),
        ("primary", theme.button_primary),
        ("primary-foreground", theme.button_primary_foreground),
        ("primary-hover", theme.button_primary_hover),
        ("primary-active", theme.button_primary_active),
        ("primary-disabled", theme.button_primary.opacity(0.15)),
        ("danger", theme.button_danger),
        ("danger-foreground", theme.button_danger_foreground),
        ("danger-hover", theme.button_danger_hover),
        ("danger-active", theme.button_danger_active),
        ("danger-disabled", theme.button_danger.opacity(0.15)),
        ("secondary-foreground", theme.secondary_foreground),
        ("field", theme.input_background()),
        ("field-disabled", theme.input.opacity(0.4)),
        ("outline-foreground", theme.button_foreground),
        ("outline-hover", theme.input.mix_oklab(clear, 0.5)),
        ("outline-active", theme.input.mix_oklab(clear, 0.7)),
        ("ghost-hover", hovered),
        ("ghost-active", theme.button_active),
        ("ghost-open", theme.secondary_active),
        ("muted-foreground", theme.muted_foreground),
        ("disabled-foreground", theme.muted_foreground.opacity(0.5)),
        ("accent", theme.accent),
        ("accent-foreground", theme.accent_foreground),
        ("picked", theme.sidebar_accent),
        ("picked-hover", theme.sidebar_accent.opacity(0.5)),
        ("row-hover", theme.list_hover),
        ("row-selected", theme.list_active),
        ("destructive", theme.danger),
        ("success", theme.success),
        ("warning", theme.warning),
        ("info", theme.info),
        ("border", theme.border),
        ("input", theme.input),
        ("link", theme.link),
        ("code", theme.muted),
        ("ring", theme.ring),
        ("focus", theme.ring.alpha(0.5)),
        ("caret", theme.caret),
        ("selection", theme.selection),
        ("overlay", theme.overlay),
        ("switch", theme.switch),
        ("switch-thumb", theme.switch_thumb),
        ("check", theme.primary),
        ("check-foreground", theme.primary_foreground),
        ("tab", theme.tab_foreground),
        ("tab-active", theme.tab_active_foreground),
        ("thumb", theme.scrollbar_thumb),
        ("thumb-hover", theme.scrollbar_thumb_hover),
    ]
    .into_iter()
    .map(|(name, color)| (name.to_owned(), css(color).into()))
    .collect();
    let radius = f32::from(theme.radius);
    let touch = Room::of(window) == Room::Page;
    let event = json!({
        "touch": touch,
        "enterSends": cx.global::<Settings>().send_key == SendKey::Enter,
        "tokens": { "cssVars": {
            "theme": {
                "radius": fixed(radius),
                "radius-item": fixed((radius - 4.).max(0.)),
                "radius-small": fixed(radius / 2.),
                "radius-box": fixed(radius.min(4.)),
                "radius-round": fixed(f32::from(theme.radius_full())),
                "radius-lg": fixed(f32::from(theme.radius_lg)),
                "finger": fixed(if touch { f32::from(FINGER) } else { 0. }),
                // Kit's `input_px` and `input_py`.
                "field-side": fixed(10.),
                "field-top": fixed(8.),
                // A phone's browser zooms in on a field with smaller text.
                "field-text": if touch { fixed(16.) } else { "0.875rem".to_owned() },
                "font-sans": format!("\"{}\"", theme.font_family),
                "font-mono": format!("\"{}\"", theme.mono_font_family),
            },
            "light": colors, "dark": colors,
        } },
    });
    Look {
        dark,
        scale,
        font: theme.font_family.clone(),
        mono: theme.mono_font_family.clone(),
        theme: event,
    }
}
