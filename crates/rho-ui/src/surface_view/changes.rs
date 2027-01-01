//! Only painted labels survive a change. Never keep a second, clickable form.
use super::{answers::Status, SurfacePanel};
use crate::{
    design::space,
    motion::{Arrival, Progress},
};
use gpui_kit::assets::IconName;
use gpui_kit::base::motion::{Transition, TransitionState};
use gpui_kit::base::{ObservedElement, TestSupportExt as _};
use gpui_kit::component::{h_flex, ActiveTheme as _, ElementExt as _, Icon, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    canvas, div, outline, AnyElement, App, BorderStyle, Bounds, InteractiveElement as _,
    IntoElement, ParentElement as _, Pixels, Point, StatefulInteractiveElement as _, Styled as _,
    Window,
};
use rho_ui_core::surface::{Axis, Button, ButtonVariant, Node, Stack, Target, Text, TextStyle};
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
enum Kind {
    Button(ButtonVariant),
    Text(TextStyle),
    Answer,
}

struct Part {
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

    pub(super) fn changing(&self) -> bool {
        self.changes.entered.get().is_some() || self.changes.from.is_some()
    }

    pub(crate) fn change(&mut self, at: Option<Arrival>) {
        self.changes.change(at.filter(|_| self.tree.is_some()));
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
            .filter(|(_, part)| matches!(part.kind, Kind::Button(_)));
        let shown = previous.map_or(1., |(p, _)| p.opacity());
        let line = h_flex()
            .id(self.id(super::Part::Control(&button.target)))
            .test_support()
            .aria_label(button.accessible_name.clone())
            .gap(space::PART)
            .text_color(cx.theme().muted_foreground)
            .child(Icon::new(IconName::Check).small().opacity(shown))
            .child(button.label.text.clone());
        let line = if let Some((p, old)) = previous {
            let shrinking = div()
                .absolute()
                .top_0()
                .left_0()
                .w(p.position(old.bounds.size.width, cx.theme().font_size))
                .h(p.position(old.bounds.size.height, cx.theme().font_size))
                .rounded(cx.theme().radius)
                .when(button.variant == ButtonVariant::Primary, |d| {
                    d.bg(cx.theme().primary)
                })
                .when(button.variant == ButtonVariant::Default, |d| {
                    d.border_1().border_color(cx.theme().border)
                })
                .opacity(1. - shown);
            div()
                .relative()
                .child(shrinking)
                .child(line)
                .into_any_element()
        } else {
            line.into_any_element()
        };
        Some(self.changes.part(
            &button.target,
            button.label.text.clone(),
            Kind::Answer,
            line,
            cx,
        ))
    }
}

impl Shown {
    fn change(&mut self, at: Option<Arrival>) {
        let Some(at) = at else {
            *self = Self::default();
            return;
        };
        if self.origin.take().is_some() {
            self.from = Some((at, self.parts.take()));
        } else if self.from.is_none() && self.entered.get().is_none() {
            self.entered.set(Some(at));
        }
    }

    pub(super) fn locate(&self) -> impl FnOnce(Rect, &mut Window, &mut App) + use<> {
        let origin = self.origin.clone();
        move |bounds, _, _| origin.set(Some(bounds.origin))
    }

    pub(super) fn frame(&mut self, window: &Window, cx: &App) {
        self.entered
            .set(self.entered.get().filter(|t| t.sample(cx).is_some()));
        self.from = self.from.take().filter(|(t, _)| t.sample(cx).is_some());
        if self.entered.get().is_some() || self.from.is_some() {
            window.request_animation_frame();
        }
        self.parts.borrow_mut().clear();
    }

    pub(super) fn button(&self, button: &Button, child: AnyElement, cx: &App) -> AnyElement {
        self.part(
            &button.target,
            button.label.text.clone(),
            Kind::Button(button.variant),
            child,
            cx,
        )
    }

    pub(super) fn text(&self, text: &Text, child: AnyElement, cx: &App) -> AnyElement {
        self.part(
            &text.target,
            text.text.clone(),
            Kind::Text(text.style),
            child,
            cx,
        )
    }

    fn previous(&self, target: &Target, cx: &App) -> Option<(Progress, &Part)> {
        let (at, parts) = self.from.as_ref()?;
        Some((at.sample(cx)?, parts.get(target)?))
    }

    fn part(
        &self,
        target: &Target,
        label: String,
        kind: Kind,
        child: AnyElement,
        cx: &App,
    ) -> AnyElement {
        let old = self.previous(target, cx);
        let opacity = old.map_or(1., |(p, part)| {
            let same = part.label == label;
            part.retained.set(same);
            let start = if same { part.opacity } else { 0. };
            start + (1. - start) * p.opacity()
        });
        let (parts, origin, key) = (self.parts.clone(), self.origin.clone(), target.clone());
        let child = div()
            .min_w_0()
            .when(
                matches!(kind, Kind::Button(_)),
                gpui_kit::Styled::flex_shrink_0,
            )
            .opacity(opacity)
            .child(child)
            .on_prepaint(move |mut bounds, _, _| {
                bounds.origin -= origin.get().unwrap_or_default();
                parts.borrow_mut().insert(
                    key,
                    Part {
                        retained: Cell::default(),
                        bounds,
                        label,
                        kind,
                        opacity,
                    },
                );
            })
            .into_any_element();
        match old {
            Some((p, part)) => p.moving(child, part.bounds.origin, self.origin.clone()),
            None => child,
        }
    }

    pub(super) fn present(
        &self,
        panel: ObservedElement<gpui_kit::Stateful<gpui_kit::Div>>,
        framed: bool,
        cx: &App,
    ) -> impl IntoElement + use<> {
        let height = self.height.clone();
        let tokens = cx.theme().motion_tokens();
        let policy = Transition::new(tokens.duration_normal * 2).easing(tokens.easing_move.clone());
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
            .when(framed, |panel| panel.child(frame))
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
                        Kind::Button(variant) => line
                            .justify_center()
                            .rounded(cx.theme().radius)
                            .when(variant == ButtonVariant::Primary, |d| {
                                d.bg(cx.theme().primary)
                            })
                            .when(variant == ButtonVariant::Default, |d| {
                                d.border_1().border_color(cx.theme().border)
                            })
                            .child(old.label.clone()),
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
