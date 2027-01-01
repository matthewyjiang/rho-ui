//! Only painted labels survive a change. Never keep a second, clickable form.
use super::{answers::Status, SurfacePanel};
use crate::{
    design::space,
    motion::{Arrival, Progress},
};
use gpui_kit::assets::IconName;
use gpui_kit::base::{ObservedElement, TestSupportExt as _};
use gpui_kit::component::{h_flex, ActiveTheme as _, ElementExt as _, Icon, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    canvas, div, outline, AnyElement, App, BorderStyle, Bounds, InteractiveElement as _,
    IntoElement, ParentElement as _, Pixels, StatefulInteractiveElement as _, Styled as _, Window,
};
use rho_ui_core::surface::{Axis, Button, ButtonVariant, Node, Stack, Target, Text, TextStyle};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
};

type Rect = Bounds<Pixels>;
#[derive(Default)]
pub(super) struct Changes {
    parts: Rc<RefCell<HashMap<Target, Part>>>,
    before: Option<Before>,
    progress: Option<Progress>,
}
struct Before {
    at: Arrival,
    bounds: Option<Rect>,
    parts: HashMap<Target, Part>,
}
#[derive(Clone, Copy)]
enum Kind {
    Button(ButtonVariant),
    Text(TextStyle),
    Answer,
}

struct Part {
    retained: Cell<bool>,
    bounds: Rect,
    label: String,
    kind: Kind,
}

impl SurfacePanel {
    pub(crate) fn entering(&self) -> Option<Arrival> {
        let before = self.changes.before.as_ref()?;
        before.bounds.is_none().then_some(before.at)
    }

    pub(super) fn changing(&self) -> bool {
        self.changes.before.is_some()
    }

    pub(crate) fn change(&mut self, at: Option<Arrival>) {
        // Several calls can arrive before the panel paints again. Only a
        // painted frame can replace the origin of the next transition.
        let mut bounds = self.waits.bounds();
        let progress = self.changes.progress.take();
        if let (Some(_), Some(before)) = (at, &self.changes.before) {
            let Some(progress) = progress else {
                return;
            };
            if let (Some(from), Some(shown)) = (before.bounds, &mut bounds) {
                shown.size.height = progress.position(from.size.height, shown.size.height);
            }
        }
        self.changes.before = at.map(|at| Before {
            at,
            bounds,
            parts: self.changes.parts.take(),
        });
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
            .previous(&button.target)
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
        ))
    }
}

impl Changes {
    pub(super) fn frame(&mut self, window: &Window, cx: &App) {
        self.progress = self.before.as_ref().and_then(|before| before.at.sample(cx));
        if self.progress.is_none() {
            self.before = None;
        } else if self.resizing() {
            window.request_animation_frame();
        }
        self.parts.borrow_mut().clear();
    }

    pub(super) fn resizing(&self) -> bool {
        self.before.as_ref().is_some_and(|old| old.bounds.is_some())
    }

    pub(super) fn button(&self, button: &Button, child: AnyElement) -> AnyElement {
        self.part(
            &button.target,
            button.label.text.clone(),
            Kind::Button(button.variant),
            child,
        )
    }

    pub(super) fn text(&self, text: &Text, child: AnyElement, cx: &App) -> AnyElement {
        let child = if let Some((p, old)) = self
            .previous(&text.target)
            .filter(|(_, old)| old.label != text.text)
        {
            let ghost = crate::decoded::markdown(
                gpui_kit::SharedString::from(format!("old-{:?}", text.target)),
                old.label.clone(),
            );
            let ghost = match old.kind {
                Kind::Text(TextStyle::Caption) => div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(ghost),
                _ => div()
                    .text_sm()
                    .child(ghost.style(crate::transcript::message_style(cx.theme().font_size, cx))),
            };
            div()
                .relative()
                .min_w_0()
                .child(div().opacity(p.opacity()).child(child))
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .w(old.bounds.size.width)
                        .opacity(1. - p.opacity())
                        .child(ghost),
                )
                .into_any_element()
        } else {
            child
        };
        self.part(
            &text.target,
            text.text.clone(),
            Kind::Text(text.style),
            child,
        )
    }

    fn previous(&self, target: &Target) -> Option<(Progress, &Part)> {
        Some((self.progress?, self.before.as_ref()?.parts.get(target)?))
    }

    fn part(&self, target: &Target, label: String, kind: Kind, child: AnyElement) -> AnyElement {
        let parts = Rc::clone(&self.parts);
        let key = target.clone();
        let child = div()
            .min_w_0()
            .when(
                matches!(kind, Kind::Button(_)),
                gpui_kit::Styled::flex_shrink_0,
            )
            .child(child)
            .on_prepaint(move |bounds, _, _| {
                parts.borrow_mut().insert(
                    key,
                    Part {
                        retained: Cell::new(false),
                        bounds,
                        label,
                        kind,
                    },
                );
            });
        match self.previous(target) {
            Some((p, old)) => {
                old.retained.set(true);
                p.moving(child.into_any_element(), old.bounds.origin)
            }
            None => child.into_any_element(),
        }
    }

    pub(super) fn present(
        &self,
        panel: ObservedElement<gpui_kit::Stateful<gpui_kit::Div>>,
        framed: Option<&Target>,
        cx: &App,
    ) -> ObservedElement<gpui_kit::Stateful<gpui_kit::Div>> {
        let Some((p, before)) = self.progress.zip(self.before.as_ref()) else {
            return panel;
        };
        let Some(from) = before.bounds else {
            return panel;
        };
        // Kit's GroupBox always draws its final border. While the height
        // changes, paint that border at the interpolated edge instead.
        let frame = canvas(
            |_, _, _| (),
            move |mut bounds, (), window, cx| {
                bounds.size.height = p.position(from.size.height, bounds.size.height);
                window.paint_quad(
                    outline(bounds, cx.theme().border, BorderStyle::Solid)
                        .corner_radii(cx.theme().radius),
                );
            },
        )
        .absolute()
        .inset_0();
        let ghosts = before
            .parts
            .values()
            .filter(|old| !old.retained.take())
            .map(|old| {
                let line = h_flex()
                    .absolute()
                    .left(old.bounds.left() - from.left())
                    .top(old.bounds.top() - from.top())
                    .w(old.bounds.size.width)
                    .h(old.bounds.size.height)
                    .opacity(1. - p.opacity());
                match old.kind {
                    Kind::Button(variant) => line
                        .justify_center()
                        .rounded(cx.theme().radius)
                        .when(variant == ButtonVariant::Primary, |line| {
                            line.bg(cx.theme().primary)
                                .text_color(cx.theme().primary_foreground)
                        })
                        .when(variant == ButtonVariant::Default, |line| {
                            line.border_1().border_color(cx.theme().border)
                        })
                        .child(old.label.clone()),
                    Kind::Text(TextStyle::Caption) => line
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(old.label.clone()),
                    Kind::Answer | Kind::Text(TextStyle::Body) => line.child(old.label.clone()),
                }
            });
        panel
            .relative()
            .when(framed.is_some(), |panel| panel.child(frame))
            .children(ghosts)
    }
}
