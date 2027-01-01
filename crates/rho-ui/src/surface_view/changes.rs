//! Only painted labels survive a change. Never keep a second, clickable form.
use super::{answers::Status, SurfacePanel};
use crate::{
    design::space,
    motion::{Arrival, Progress},
};
use gpui_kit::assets::IconName;
use gpui_kit::base::motion::TransitionState;
use gpui_kit::base::{ObservedElement, TestSupportExt as _};
use gpui_kit::component::{h_flex, ActiveTheme as _, Icon, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    canvas, div, outline, AnyElement, App, BorderStyle, Bounds, Hsla, InteractiveElement as _,
    IntoElement, ParentElement as _, Pixels, Point, StatefulInteractiveElement as _, Styled as _,
    Window,
};
use rho_ui_core::surface::{Axis, Button, ButtonVariant, Node, Stack, Target, TextStyle};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
};

type Rect = Bounds<Pixels>;
type Parts = HashMap<Target, Part>;
/// The row owns scrolling. Keep only card-local positions and the height
/// Kit is showing, independent of where the list places the row.
#[derive(Default)]
pub(super) struct Shown {
    entered: Cell<Option<Arrival>>,
    height: TransitionState<Pixels>,
    origin: Rc<Cell<Option<Point<Pixels>>>>,
    parts: Rc<RefCell<Parts>>,
    from: Option<(Arrival, Parts)>,
}
#[derive(Clone, Copy)]
pub(super) enum Kind {
    Button(Paint),
    Text(TextStyle),
    Answer,
}

#[derive(Clone, Copy)]
pub(super) struct Paint {
    variant: ButtonVariant,
    icon: Option<IconName>,
    ink: Hsla,
    fill: Hsla,
    sent: bool,
}

struct Part {
    place: TransitionState<Rect>,
    opacity: f32,
    retained: Cell<bool>,
    bounds: Rect,
    label: String,
    kind: Kind,
}

impl SurfacePanel {
    pub(crate) fn limit_entrance(&self, allow: impl FnOnce(Arrival) -> bool) {
        let start = &self.changes.entered;
        start.set(start.get().filter(|at| allow(*at)));
    }

    pub(crate) fn change(&mut self, at: Option<Arrival>) {
        let shown = &mut self.changes;
        let Some(at) = at.filter(|_| self.tree.is_some()) else {
            *shown = Shown::default();
            return;
        };
        if shown.origin.take().is_some() {
            shown.from = Some((at, shown.parts.take()));
        } else if shown.active().is_none() {
            shown.entered.set(Some(at));
        }
    }

    pub(crate) fn has_receipt(&self) -> bool {
        self.controls
            .values()
            .any(|c| c.status.get() == Some(Status::Sent))
    }

    /// Only collapse a complete row of mutually exclusive answers, never
    /// a form whose fields still need their original controls.
    pub(super) fn receipt(&self, stack: &Stack, cx: &App) -> Option<AnyElement> {
        if stack.axis != Axis::Horizontal {
            return None;
        }
        let mut sent = None;
        for child in &stack.children {
            let Node::Button(button) = &child.node else {
                return None;
            };
            match self.controls[&button.target].status.get()? {
                Status::Alternative => {}
                Status::Sent if sent.is_none() && !button.label.text.is_empty() => {
                    sent = Some(button);
                }
                _ => return None,
            }
        }
        let button = sent?;
        if self.tree.as_ref()?.root.descendants().any(|node| {
            matches!(
                node,
                Node::Field(_) | Node::CheckBox(_) | Node::Slider(_) | Node::Choices(_)
            )
        }) {
            return None;
        }
        let previous = self
            .changes
            .previous(&button.target, cx)
            .filter(|(_, part)| matches!(part.kind, Kind::Button(..)));
        let shown = previous.map_or(1., |(p, _)| p.opacity());
        let shrinking = previous.map(|(p, old)| {
            let shrink = |side| p.position(side, cx.theme().font_size);
            old.button_face(div().absolute().top_0().left_0(), cx)
                .w(shrink(old.bounds.size.width))
                .h(shrink(old.bounds.size.height))
                .opacity(1. - shown)
        });
        let line = h_flex()
            .id(self.id(super::Part::Control(&button.target)))
            .test_support()
            .aria_label(button.accessible_name.clone())
            .gap(space::PART)
            .text_color(cx.theme().muted_foreground)
            .relative()
            .children(shrinking)
            .child(Icon::new(IconName::Check).small().opacity(shown))
            .child(button.label.text.clone())
            .into_any_element();
        let picked = (&button.target, button.label.text.clone(), Kind::Answer);
        Some(self.changes.track(picked, line, cx))
    }
}

impl Part {
    /// Kit has no paint-only button. A fading copy must not take clicks or focus.
    fn button_face(&self, line: gpui_kit::Div, cx: &App) -> gpui_kit::Div {
        let Kind::Button(paint) = self.kind else {
            return line;
        };
        line.rounded(cx.theme().radius)
            .bg(paint.fill)
            .text_color(paint.ink)
            .when(paint.variant == ButtonVariant::Default, |d| {
                d.border_1().border_color(cx.theme().border)
            })
    }
}

impl Shown {
    pub(super) fn button_ink(
        &self,
        key: Target,
    ) -> impl FnOnce(Rect, &mut Window, &mut App) + use<> {
        let parts = Rc::clone(&self.parts);
        move |_, w, _| {
            if let Some(Part {
                kind: Kind::Button(paint),
                ..
            }) = parts.borrow_mut().get_mut(&key)
            {
                paint.ink = w.text_style().color;
            }
        }
    }

    pub(super) fn active(&self) -> Option<Arrival> {
        self.from.as_ref().map(|(at, _)| *at).or(self.entered.get())
    }

    pub(super) fn locate(&self) -> impl FnOnce(Rect, &mut Window, &mut App) + use<> {
        let (origin, parts) = (Rc::clone(&self.origin), Rc::clone(&self.parts));
        move |bounds, _, _| {
            origin.set(Some(bounds.origin));
            parts.borrow_mut().clear();
        }
    }

    pub(super) fn frame(&mut self, window: &Window, cx: &App) {
        self.entered
            .set(self.entered.get().filter(|t| t.sample(cx).is_some()));
        self.from = self.from.take().filter(|(t, _)| t.sample(cx).is_some());
        if self.active().is_some() {
            window.request_animation_frame();
        }
    }

    fn previous(&self, target: &Target, cx: &App) -> Option<(Progress, &Part)> {
        let (at, parts) = self.from.as_ref()?;
        Some((at.sample(cx)?, parts.get(target)?))
    }

    pub(super) fn button(
        &self,
        b: &Button,
        status: Option<Status>,
        tint: Option<Hsla>,
        child: AnyElement,
        cx: &App,
    ) -> AnyElement {
        // Kit's icon-only buttons have no text child to sample. Adding one would
        // change their layout from a square to a padded text button.
        let t = cx.theme();
        let (ink, fill) = match b.variant {
            ButtonVariant::Primary => (t.button_primary_foreground, t.button_primary),
            ButtonVariant::Default => (t.button_foreground, t.transparent),
            ButtonVariant::Borderless => (t.secondary_foreground, t.transparent),
        };
        let paint = Paint {
            variant: b.variant,
            icon: b.label.icon.as_deref().map(super::icons::lucide),
            sent: status == Some(Status::Sent),
            ink: tint.unwrap_or(ink),
            // Kit's ButtonVariant::disabled.
            fill: if tint.is_some() {
                fill.opacity(0.15)
            } else {
                fill
            },
        };
        self.track(
            (&b.target, b.label.text.clone(), Kind::Button(paint)),
            child,
            cx,
        )
    }

    pub(super) fn track(
        &self,
        (target, label, kind): (&Target, String, Kind),
        child: AnyElement,
        cx: &App,
    ) -> AnyElement {
        let old = self.previous(target, cx);
        let opacity = old.map_or(1., |(p, part)| {
            let same = part.label == label
                && match (kind, part.kind) {
                    (Kind::Button(a), Kind::Button(b)) => a.icon == b.icon,
                    _ => true,
                };
            part.retained.set(same);
            let start = if same { part.opacity } else { 0. };
            start + (1. - start) * p.opacity()
        });
        let (parts, origin) = (Rc::clone(&self.parts), Rc::clone(&self.origin));
        let key = target.clone();
        let button = matches!(kind, Kind::Button(..));
        let child = div()
            .min_w_0()
            .when(button, gpui_kit::Styled::flex_shrink_0)
            .opacity(opacity)
            .child(child);
        let place = parts
            .borrow()
            .get(target)
            .map(|p| p.place.clone())
            .or_else(|| old.map(|(_, p)| p.place.clone()))
            .unwrap_or_default();
        let policy = Arrival::transition(self.active(), cx);
        crate::motion::place(child.into_any_element(), move |mut rect, w, cx| {
            rect.origin -= origin.get().unwrap_or_default();
            let mut bounds = place.sample(rect, policy, w, cx).value;
            // Kit's icon button is square even when the column stretches its wrapper.
            if button && label.is_empty() {
                bounds.size.width = bounds.size.height;
            }
            let part = Part {
                retained: Cell::default(),
                bounds,
                label,
                kind,
                opacity,
                place,
            };
            parts.borrow_mut().insert(key, part);
            let mask = (!button && bounds.size.height < rect.size.height).then(|| {
                let mut clip = bounds;
                clip.origin += origin.get().unwrap_or_default();
                gpui_kit::ContentMask { bounds: clip }
            });
            (bounds.origin - rect.origin, mask)
        })
    }

    pub(super) fn present(
        &self,
        panel: ObservedElement<gpui_kit::Stateful<gpui_kit::Div>>,
        framed: Option<&Target>,
        cx: &App,
    ) -> impl IntoElement + use<> {
        let height = self.height.clone();
        let policy = Arrival::transition(self.active(), cx);
        // Kit's GroupBox cannot paint its border at a different height than its layout.
        let frame = canvas(
            move |bounds, w, cx| height.sample(bounds.size.height, policy, w, cx).value,
            |mut bounds, h, w, cx| {
                bounds.size.height = h;
                w.paint_quad(
                    outline(bounds, cx.theme().border, BorderStyle::Solid)
                        .corner_radii(cx.theme().radius),
                );
            },
        )
        .absolute()
        .inset_0();
        let panel = panel
            .relative()
            .when(framed.is_some(), |panel| panel.child(frame))
            .when_some(self.entered.get().and_then(|t| t.sample(cx)), |panel, p| {
                p.plain(panel, cx)
            });
        let Some((at, parts)) = &self.from else {
            return panel;
        };
        let Some(p) = at.sample(cx) else {
            return panel;
        };
        panel.children(
            parts
                .values()
                .filter(|part| !part.retained.take())
                .map(|old| {
                    let line = h_flex()
                        .absolute()
                        .left(old.bounds.left())
                        .top(old.bounds.top())
                        .w(old.bounds.size.width)
                        .h(old.bounds.size.height)
                        .opacity(old.opacity * (1. - p.opacity()));
                    match old.kind {
                        Kind::Button(paint) => {
                            let icon = if paint.sent {
                                Some(super::render::check(cx))
                            } else {
                                paint.icon.map(Icon::new)
                            };
                            let line = old
                                .button_face(line.justify_center(), cx)
                                .gap(space::PART)
                                .children(icon.map(|icon| {
                                    if paint.icon.is_some() {
                                        icon.with_size(crate::design::FIELD)
                                    } else {
                                        icon.size(super::render::CHECK)
                                    }
                                }));
                            line.when(!old.label.is_empty(), |d| d.child(old.label.clone()))
                        }
                        Kind::Text(style) => line
                            .when(style == TextStyle::Caption, |d| {
                                d.text_xs().text_color(cx.theme().muted_foreground)
                            })
                            .child(crate::decoded::markdown(
                                gpui_kit::SharedString::from(format!("old-{:?}", old.bounds)),
                                old.label.clone(),
                            )),
                        Kind::Answer => line.child(old.label.clone()),
                    }
                }),
        )
    }
}
