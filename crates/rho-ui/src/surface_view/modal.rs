//! A surface's modals: a line that shows and hides the modal's content
//! under it, in the surface itself. Only the panel knows which are open.

use std::{cell::Cell, rc::Rc, time::Duration};

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    collapsible::Collapsible,
    h_flex, v_flex, ActiveTheme as _, Disableable as _, ElementExt as _, Icon, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, rems, AnyElement, App, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    Pixels, Styled as _,
};
use rho_ui_core::surface::{Axis, Modal, Node, Stack, Target};
use web_time::Instant;

use super::{emit, icons::lucide, Handle, Part, SurfaceEvent, SurfacePanel};
use crate::{decoded, design::space, session_list::plain_title, transcript};

/// The width of a trigger's chevron, in rems: the guide beside the content
/// hangs under its middle.
const CHEVRON_REMS: f32 = 0.75;

/// How long what a modal opened is kept in view as it grows: a diagram in
/// it draws after the rest.
const REVEAL_FOR: Duration = Duration::from_secs(1);

/// A modal that was opened, to be scrolled into view.
pub(super) struct Opening {
    target: Target,
    since: Instant,
    /// How tall it was, with its line, when last scrolled into view. A
    /// frame that doesn't change that leaves the user's scrolling alone.
    height: Rc<Cell<Pixels>>,
}

/// Whether `node` is a modal, or a row with one in it.
pub(super) fn is_modal_line(node: &Node) -> bool {
    match node {
        Node::Modal(_) => true,
        Node::Stack(stack) => modals_in_row(stack).next().is_some(),
        _ => false,
    }
}

/// The modals that are children of the row `stack`; none for a column.
pub(super) fn modals_in_row(stack: &Stack) -> impl Iterator<Item = &Modal> {
    let children = match stack.axis {
        Axis::Horizontal => stack.children.as_slice(),
        Axis::Vertical => &[],
    };
    children.iter().filter_map(|child| match &child.node {
        Node::Modal(modal) => Some(modal),
        _ => None,
    })
}

impl SurfacePanel {
    /// The line that shows and hides `modal`'s content.
    pub(super) fn render_trigger(&self, modal: &Modal, panel: &Handle, cx: &App) -> AnyElement {
        let open = self.open.contains(&modal.target);
        let (panel, target) = (panel.clone(), modal.target.clone());
        let chevron = if open {
            Lucide::ChevronDown
        } else {
            Lucide::ChevronRight
        };
        let button = Button::new(self.id(Part::Control(&modal.target)))
            .ghost()
            .small()
            // Its chevron over the edge of what is around it, past its
            // padding.
            .ml_neg_2()
            // Kit's button is one line tall and never narrower than its
            // label, and a title can take two.
            .h_auto()
            .min_h_6()
            .min_w_0()
            .flex_shrink(1.)
            .accessibility_label(plain_title(modal.accessible_name.clone()))
            .aria_expanded(open)
            .disabled(modal.content.is_none())
            .child(
                Icon::new(chevron)
                    .size(rems(CHEVRON_REMS))
                    .flex_shrink_0()
                    .text_color(cx.theme().muted_foreground),
            )
            .when_some(modal.trigger.icon.as_deref(), |button, icon| {
                button.child(Icon::new(lucide(icon)).small().flex_shrink_0())
            })
            .child(
                div()
                    .min_w_0()
                    .whitespace_normal()
                    .child(decoded::markdown("title", modal.trigger.text.clone())),
            )
            .on_click(move |_, _, cx| {
                emit(&panel, SurfaceEvent::Toggle(target.clone()), cx);
            });
        // Kit centers what a button says once it is wider than that.
        h_flex().child(button).into_any_element()
    }

    /// Opens the modal `target`, or shuts it.
    pub(crate) fn toggle(&mut self, target: &Target, cx: &mut Context<'_, Self>) {
        self.opening = None;
        if !self.open.remove(target) {
            self.open.insert(target.clone());
            self.opening = Some(Opening {
                target: target.clone(),
                since: cx.background_executor().now(),
                height: Rc::default(),
            });
        }
        cx.notify();
    }

    /// `line`, over what those of its `modals` that are open show.
    pub(super) fn with_contents<'a>(
        &self,
        line: AnyElement,
        modals: impl Iterator<Item = &'a Modal>,
        panel: &Handle,
        cx: &App,
    ) -> AnyElement {
        let open: Vec<_> = modals
            .filter(|modal| self.open.contains(&modal.target))
            .collect();
        let now = cx.background_executor().now();
        let opening = self.opening.as_ref().filter(|opening| {
            open.iter().any(|modal| modal.target == opening.target)
                && now.saturating_duration_since(opening.since) <= REVEAL_FOR
        });
        let contents = open.iter().filter_map(|modal| {
            let content = modal.content.as_deref()?;
            Some(
                div()
                    .id(self.id(Part::Modal(&modal.target)))
                    .test_support()
                    .ml(rems(CHEVRON_REMS / 2.))
                    .pl(rems(CHEVRON_REMS / 2.) + space::PART)
                    .border_l_1()
                    .border_color(cx.theme().border)
                    .child(self.render_node(content, panel, cx)),
            )
        });
        Collapsible::new()
            .w_full()
            .gap(space::SIBLING)
            .open(!open.is_empty())
            .child(line)
            .content(v_flex().w_full().gap(space::SIBLING).children(contents))
            .when_some(opening, |this, opening| {
                let height = Rc::clone(&opening.height);
                this.on_prepaint(move |bounds, window, _| {
                    if height.replace(bounds.size.height) != bounds.size.height {
                        transcript::show_opened(bounds, window);
                    }
                })
            })
            .into_any_element()
    }
}
