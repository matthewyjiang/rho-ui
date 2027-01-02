//! A panel's view in a page: `web/panels.js` has nsh's player draw it in an
//! HTML element over the canvas, and this keeps that over the place GPUI
//! gives it, less what GPUI draws over it.

use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
    time::Duration,
};

use futures::channel::mpsc::UnboundedSender;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{
    canvas, deferred, div, point, AnyElement, App, AppContext as _, Bounds, FocusHandle, Hitbox,
    HitboxBehavior, InteractiveElement as _, IntoElement as _, MouseDownEvent, MouseUpEvent,
    ParentElement as _, Pixels, PlatformInput, Point, Styled as _, Subscription, Window,
};
use js_sys::{Array, Function, Object, Reflect};
use rho_ui_core::panel::PanelCode;
use serde_json::Value;
use wasm_bindgen::{closure::Closure, prelude::wasm_bindgen, JsCast as _, JsValue};

use web_sys::HtmlElement;

use super::{css, Heard, Look, ENTRY};
use crate::web::files::document;

/// How a [`Call`](super::Call) is answered.
pub(super) type Reply = Box<dyn FnOnce(Result<Value, String>)>;

#[wasm_bindgen]
extern "C" {
    /// `Panel` of `web/panels.js`.
    type Panel;

    #[wasm_bindgen(method)]
    fn run(this: &Panel, entry: &str, modules: &Array, look: &Object);
    #[wasm_bindgen(method)]
    fn send(this: &Panel, event: &str, json: &str);
    #[wasm_bindgen(method)]
    fn wear(this: &Panel, look: &Object);
    #[wasm_bindgen(method)]
    fn place(this: &Panel, at: &Array, shown: &Array, holes: &Array, radius: f32, dim: &str);
    #[wasm_bindgen(method)]
    fn enter(this: &Panel);
    #[wasm_bindgen(method)]
    fn hide(this: &Panel);
    #[wasm_bindgen(method)]
    fn close(this: &Panel);
}

thread_local! {
    /// The class [`Panel`], from when a panel first opens.
    static PANEL: Function = Function::new_no_args(include_str!("../../../web/panels.js"))
        .call0(&JsValue::NULL)
        .expect("Rho UI's own code runs")
        .unchecked_into();
}

/// See [`super::PanelSurface`]. Dropping it ends the code.
pub(super) struct Script {
    page: Rc<Panel>,
    /// What stands for the panel among what Tab goes through.
    focus: FocusHandle,
    _entered: Subscription,
    /// What the page calls, as long as the panel is there.
    _ask: Closure<dyn Fn(String, String, Function, Function)>,
    _say: Closure<dyn Fn(String, bool)>,
    _leave: Closure<dyn Fn(bool)>,
    _taken: Closure<dyn Fn()>,
    _pressed: Closure<dyn Fn(f32, f32, bool)>,
}

impl Drop for Script {
    fn drop(&mut self) {
        self.page.close();
    }
}

impl Script {
    /// Nothing runs yet. What the code says goes to `heard`.
    pub(super) fn new(heard: UnboundedSender<Heard>, window: &mut Window, cx: &mut App) -> Self {
        let ask = Closure::<dyn Fn(String, String, Function, Function)>::new({
            let heard = heard.clone();
            move |name: String, json: String, resolve: Function, reject: Function| {
                let answer: Reply = Box::new(move |answer| {
                    let (settle, said) = match answer {
                        Ok(value) => (resolve, value.to_string()),
                        Err(why) => (reject, why),
                    };
                    let _ = settle.call1(&JsValue::NULL, &said.into());
                });
                let data: Value = serde_json::from_str(&json).unwrap_or_default();
                if let Some(call) = Heard::call(&name, &data, answer) {
                    let _ = heard.unbounded_send(call);
                }
            }
        });
        let say = Closure::<dyn Fn(String, bool)>::new(move |why, ended| {
            let _ = heard.unbounded_send(if ended {
                Heard::Ended(why)
            } else {
                Heard::Failed(why)
            });
        });
        let focus = cx.focus_handle().tab_stop(true);
        let leave = Closure::<dyn Fn(bool)>::new({
            let (focus, shown, app) = (focus.clone(), window.window_handle(), cx.to_async());
            move |back| {
                hold_keyboard();
                let _ = app.clone().update_window(shown, |_, window, cx| {
                    window.focus(&focus, cx);
                    if back {
                        window.focus_prev(cx);
                    } else {
                        window.focus_next(cx);
                    }
                });
            }
        });
        // Whether the page has given the panel the keyboard already.
        let has = Rc::new(Cell::new(false));
        let taken = Closure::<dyn Fn()>::new({
            let (focus, shown, app) = (focus.clone(), window.window_handle(), cx.to_async());
            let has = Rc::clone(&has);
            move || {
                let _ = app.clone().update_window(shown, |_, window, cx| {
                    if !focus.is_focused(window) {
                        has.set(true);
                        window.focus(&focus, cx);
                    }
                });
            }
        });
        let pressed = Closure::<dyn Fn(f32, f32, bool)>::new({
            let (focus, shown, app) = (focus.clone(), window.window_handle(), cx.to_async());
            let has = Rc::clone(&has);
            move |x, y, again| {
                let _ = app.clone().update_window(shown, |_, window, cx| {
                    has.set(!focus.is_focused(window));
                    press(at(x, y), if again { 2 } else { 1 }, window, cx);
                });
            }
        });
        let args = [
            ask.as_ref(),
            say.as_ref(),
            leave.as_ref(),
            taken.as_ref(),
            pressed.as_ref(),
        ];
        let page = PANEL
            .with(|panel| Reflect::construct(panel, &args.into_iter().collect()))
            .expect("Rho UI's own code runs");
        let page: Rc<Panel> = Rc::new(page.unchecked_into());
        let entered = window.on_focus_in(&focus, cx, {
            let page = Rc::clone(&page);
            move |_, _| {
                if !has.replace(false) {
                    page.enter();
                }
            }
        });
        Self {
            page,
            focus,
            _entered: entered,
            _ask: ask,
            _say: say,
            _leave: leave,
            _taken: taken,
            _pressed: pressed,
        }
    }

    /// Runs `code`, in place of what ran.
    pub(super) fn run(&self, code: &PanelCode, look: &Look, _: &mut App) {
        let own = code.rho_ui.iter().map(|(name, code)| (&**name, &**code));
        let modules: Array = own
            .chain([("view", &*code.view)])
            .map(|(name, code)| Array::of2(&name.into(), &code.into()))
            .collect();
        self.page.run(ENTRY, &modules, &page_look(look));
    }

    /// Ends the code, whose posts are in `heard` as soon as it makes them.
    pub(super) fn stop(self, _: &App) {
        drop(self);
    }

    /// Tells the code, once it runs.
    pub(super) fn send(&self, event: &str, data: &Value, _: &App) {
        self.page.send(event, &data.to_string());
    }

    pub(super) fn wear(&self, look: &Look, _: &mut App) {
        self.page.wear(&page_look(look));
    }

    pub(super) fn element(&self) -> AnyElement {
        div()
            .size_full()
            .track_focus(&self.focus)
            .child(place(&self.page))
            .into_any_element()
    }
}

/// Has GPUI hear of a press on a panel's element, which closes a menu.
fn press(position: Point<Pixels>, click_count: usize, window: &mut Window, cx: &mut App) {
    let down = MouseDownEvent {
        position,
        click_count,
        ..MouseDownEvent::default()
    };
    let up = MouseUpEvent {
        position,
        click_count,
        ..MouseUpEvent::default()
    };
    window.dispatch_event(PlatformInput::MouseDown(down), cx);
    window.dispatch_event(PlatformInput::MouseUp(up), cx);
}

/// Has GPUI hear the keyboard again, through its hidden field.
fn hold_keyboard() {
    let field = document().and_then(|page| page.query_selector("body > textarea").ok().flatten());
    if let Some(field) = field.and_then(|field| field.dyn_into::<HtmlElement>().ok()) {
        let _ = field.focus();
    }
}

fn page_look(look: &Look) -> Object {
    let object = Object::new();
    let fields: [(&str, JsValue); 4] = [
        ("dark", look.dark.into()),
        ("scale", look.scale.into()),
        ("font", look.font.as_ref().into()),
        ("mono", look.mono.as_ref().into()),
    ];
    for (name, value) in fields {
        let _ = Reflect::set(&object, &name.into(), &value);
    }
    object
}

/// A panel's element while GPUI draws it: GPUI drops this, its state, with
/// the first frame that doesn't.
struct Drawn {
    page: Rc<Panel>,
    /// Where it is, and what lies between it and what comes over it.
    at: RefCell<Option<(Hitbox, Hitbox)>>,
    /// Whether the next frame looks again ([`follow`]).
    looking: Cell<bool>,
    /// What the page was told last, which it isn't told again.
    told: RefCell<Option<Place>>,
}

impl Drop for Drawn {
    fn drop(&mut self) {
        self.page.hide();
    }
}

/// Where the page puts the panel.
#[derive(Clone, PartialEq)]
struct Place {
    at: Bounds<Pixels>,
    shown: Bounds<Pixels>,
    /// The boxes over it.
    holes: Vec<Bounds<Pixels>>,
    /// Their corners' radius.
    radius: f32,
    /// The color a dialog that takes the window dims the rest with, else
    /// nothing.
    dim: String,
}

/// How often a panel looks for what came over it. GPUI tells nobody, and
/// needn't draw the panel again for a notification.
const LOOK: Duration = Duration::from_millis(100);

/// Keeps the page's `panel` where this element is.
fn place(panel: &Rc<Panel>) -> impl gpui_kit::IntoElement {
    let page = Rc::clone(panel);
    // It takes no mouse from what is under it. A dialog's backdrop is under it
    // and over the panel, and what else can cover the panel is over it.
    let probe: Rc<RefCell<Option<Hitbox>>> = Rc::default();
    let put = Rc::clone(&probe);
    let between = canvas(
        move |bounds, window, _| {
            put.replace(Some(window.insert_hitbox(bounds, HitboxBehavior::Normal)));
        },
        |_, (), _, _| {},
    );
    let own = canvas(
        |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
        move |_, hitbox, window, cx| {
            let key = Rc::as_ptr(&page).addr();
            let (drawn, new) = window.with_global_id(("panel-page", key).into(), |id, window| {
                window.with_element_state(id, |drawn: Option<Rc<Drawn>>, _| {
                    let new = drawn.is_none();
                    let drawn = drawn.unwrap_or_else(|| {
                        Rc::new(Drawn {
                            page,
                            at: RefCell::default(),
                            looking: Cell::default(),
                            told: RefCell::default(),
                        })
                    });
                    ((Rc::clone(&drawn), new), drawn)
                })
            });
            let drawn = Rc::downgrade(&drawn);
            if new {
                let drawn = Weak::clone(&drawn);
                window
                    .spawn(cx, async move |cx| {
                        while drawn.strong_count() > 0 {
                            cx.background_executor().timer(LOOK).await;
                            if cx.update(|window, cx| follow(&drawn, window, cx)).is_err() {
                                return;
                            }
                        }
                    })
                    .detach();
            }
            // Once this frame is the drawn one, and before the browser shows it.
            window.defer(cx, move |window, cx| {
                if let (Some(drawn), Some(probe)) = (drawn.upgrade(), probe.take()) {
                    drawn.at.replace(Some((hitbox, probe)));
                }
                follow(&drawn, window, cx);
            });
        },
    );
    div()
        .relative()
        .size_full()
        .child(own.size_full())
        .child(deferred(between.absolute().inset_0()).with_priority(1))
}

/// Puts the panel where it was drawn last, less what lies over it, and does
/// so again with each frame while something does.
fn follow(drawn: &Weak<Drawn>, window: &mut Window, cx: &App) {
    let Some(panel) = drawn.upgrade() else { return };
    let Some((hitbox, probe)) = panel.at.borrow().clone() else {
        return;
    };
    let shown = hitbox.content_mask.bounds.intersect(&hitbox.bounds);
    let covered = |x: f32, y: f32| !probe.is_hovered_at(at(x, y), window);
    let holes = holes(shown, covered);
    let theme = cx.theme();
    let dimmed = dimmed(shown, &holes, &hitbox, window);
    let place = Place {
        at: hitbox.bounds,
        shown,
        holes,
        radius: f32::from(theme.radius),
        dim: if dimmed {
            css(theme.overlay)
        } else {
            String::new()
        },
    };
    let over = dimmed || !place.holes.is_empty();
    if panel.told.borrow().as_ref() != Some(&place) {
        let holes: Array = place.holes.iter().map(sides).collect();
        let (at, shown) = (sides(&place.at), sides(&place.shown));
        panel
            .page
            .place(&at, &shown, &holes, place.radius, &place.dim);
        panel.told.replace(Some(place));
    }
    if over && !panel.looking.replace(true) {
        let drawn = Weak::clone(drawn);
        window.on_next_frame(move |window, cx| {
            if let Some(panel) = drawn.upgrade() {
                panel.looking.set(false);
            }
            follow(&drawn, window, cx);
        });
    }
}

/// Whether a dialog's backdrop, which is under what [`follow`] probes, takes
/// the mouse from the panel. It does wherever the dialog's own box isn't, so
/// one point outside the `holes` tells.
fn dimmed(
    shown: Bounds<Pixels>,
    holes: &[Bounds<Pixels>],
    panel: &Hitbox,
    window: &Window,
) -> bool {
    let mut spots = grid(shown).map(|(x, y)| at(x, y));
    spots
        .find(|spot| !holes.iter().any(|hole| hole.contains(spot)))
        .is_some_and(|spot| !panel.is_hovered_at(spot, window))
}

/// How far apart the points are at which a panel looks for what covers it:
/// less than the least thing that does, a menu of one row.
const STEP: f32 = 24.;

/// Where the panel's own resize handle ends, which lies over its left edge.
const HANDLE: f32 = 6.;

fn at(x: f32, y: f32) -> Point<Pixels> {
    point(x.into(), y.into())
}

/// The points at which a panel shown at `shown` looks.
fn grid(shown: Bounds<Pixels>) -> impl Iterator<Item = (f32, f32)> {
    let [left, top, right, bottom] = inside(shown);
    line(top, bottom).flat_map(move |y| line(left, right).map(move |x| (x, y)))
}

/// `shown`'s left, top, right and bottom, half a pixel in, past the handle.
fn inside(shown: Bounds<Pixels>) -> [f32; 4] {
    [
        f32::from(shown.left()) + HANDLE,
        f32::from(shown.top()) + 0.5,
        f32::from(shown.right()) - 0.5,
        f32::from(shown.bottom()) - 0.5,
    ]
}

fn line(from: f32, to: f32) -> impl Iterator<Item = f32> {
    std::iter::successors(Some(from), |at| Some(at + STEP))
        .take_while(move |at| *at < to)
        .chain([to])
}

/// The boxes in `shown` in which `covered` says a point is, one for each
/// thing that covers it, unless they touch.
fn holes(shown: Bounds<Pixels>, covered: impl Fn(f32, f32) -> bool) -> Vec<Bounds<Pixels>> {
    let [left, top, right, bottom] = inside(shown);
    let mut found: Vec<Bounds<Pixels>> = Vec::new();
    for (x, y) in grid(shown) {
        let known = |hole: &Bounds<Pixels>| hole.contains(&at(x, y));
        if found.iter().any(known) || !covered(x, y) {
            continue;
        }
        // From the first point that is covered outward, each edge in turn.
        let edge = |from: f32, limit: f32, covered: &dyn Fn(f32) -> bool| {
            let (mut within, step) = (from, STEP.copysign(limit - from));
            let mut beyond = loop {
                let next = within + step;
                if (next - limit) * step >= 0. {
                    if covered(limit) {
                        return limit;
                    }
                    break limit;
                }
                if !covered(next) {
                    break next;
                }
                within = next;
            };
            while (beyond - within).abs() > 0.5 {
                let middle = f32::midpoint(within, beyond);
                if covered(middle) {
                    within = middle;
                } else {
                    beyond = middle;
                }
            }
            beyond
        };
        let l = edge(x, left, &|x| covered(x, y));
        let r = edge(x, right, &|x| covered(x, y));
        // Where its sides are straight, not at a round corner.
        let middle = f32::midpoint(l, r);
        let t = edge(y, top, &|y| covered(middle, y));
        let b = edge(y, bottom, &|y| covered(middle, y));
        let across = f32::midpoint(t, b);
        let l = edge(middle, left, &|x| covered(x, across));
        let r = edge(middle, right, &|x| covered(x, across));
        // What reaches the handle goes on under it.
        let l = if l <= left { l - HANDLE } else { l };
        found.push(Bounds::from_corners(
            at(l.floor(), t.floor()),
            at(r.ceil(), b.ceil()),
        ));
    }
    found
}

/// Left, top, width and height, in CSS pixels.
fn sides(bounds: &Bounds<Pixels>) -> Array {
    [
        bounds.left(),
        bounds.top(),
        bounds.size.width,
        bounds.size.height,
    ]
    .into_iter()
    .map(|side| JsValue::from(f32::from(side)))
    .collect()
}
