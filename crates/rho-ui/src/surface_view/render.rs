//! What a panel draws for each node of its tree.

use std::{iter, rc::Rc};

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    group_box::{GroupBox, GroupBoxVariants as _},
    h_flex,
    separator::Separator,
    spinner::Spinner,
    tab::{Tab, TabBar},
    text::MarkdownExtensions,
    v_flex, ActiveTheme as _, Disableable as _, ElementExt as _, Icon, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, rems, AnyElement, App, Div, IntoElement, ParentElement as _, Pixels, Rems,
    SharedString, Styled as _, Window,
};
use rho_ui_core::surface::{
    Align, Axis, Button as SurfaceButton, ButtonVariant, Card, Child, Justify, Label, Node,
    Placeholder, Stack, Tabs, Text, TextStyle,
};

use super::{
    answers::Status, collapsible::Block, emit, icons::lucide, pointer::Does, Carries, Handle, Part,
    SurfaceEvent, SurfacePanel,
};
use crate::{
    design::{self, space},
    transcript::{code_actions, message_style},
    web_link,
};

/// How a button takes the room it has.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Fit {
    /// As wide as its label.
    Label,
    /// As wide as the room it is given, where a longer label wraps.
    Share,
}

/// The check of a sent button.
pub(super) const CHECK: Rems = Rems(0.75);

/// What the check takes before a label, with its gap. A label without an
/// icon always has this much room beside it, so sending moves nothing.
const CHECK_ROOM: Rems = Rems(CHECK.0 + space::PART.0);

/// How wide a button draws `label` in Kit's medium size.
pub(super) fn button_width(label: &Label, window: &Window) -> Pixels {
    let beside = if label.icon.is_some() {
        rems(1.5) // Kit's icon and the gap after it.
    } else {
        CHECK_ROOM
    };
    width_around(&label.text, rems(1.25) + beside, window)
}

/// How wide a button draws `label` with `around` of padding and marks.
pub(super) fn width_around(label: &str, around: Rems, window: &Window) -> Pixels {
    let around = around.to_pixels(window.rem_size()) + BORDERS;
    design::text_width(label, rems(0.875), window) + around.ceil()
}

/// A button's left and right border.
#[expect(
    clippy::disallowed_methods,
    reason = "Kit draws a button's border 1 px wide"
)]
const BORDERS: Pixels = px(2.);

pub(super) fn check(cx: &App) -> Icon {
    Icon::new(Lucide::Check).text_color(cx.theme().primary)
}

/// `button` as [`Fit::Share`] has it.
pub(super) fn share_room(button: Button) -> Button {
    button.w_full().h_auto().min_h_8().py_1()
}

/// What a button says, after its check once `status` is sent. One with an
/// icon shows the check, and the spinner before it, in the icon's place.
pub(super) fn button_label(label: &Label, fit: Fit, status: Option<Status>, cx: &App) -> Div {
    let text = div()
        .min_w_0()
        .map(|text| match fit {
            Fit::Label => text.text_ellipsis(),
            Fit::Share => text.whitespace_normal(),
        })
        .child(label.text.clone());
    let line = h_flex().min_w_0();
    if label.icon.is_some() {
        return line.child(text);
    }
    match status {
        Some(Status::Sent) => line
            .gap(space::PART)
            .child(check(cx).size(CHECK).flex_shrink_0())
            .child(text),
        // Kit would make room for a spinner before the label. Over it, the
        // button keeps its size.
        Some(Status::Sending) => {
            let spinner = h_flex()
                .absolute()
                .inset_0()
                .justify_center()
                .child(Spinner::new().small());
            line.relative()
                .px(rems(CHECK_ROOM.0 / 2.))
                .child(text.opacity(0.))
                .child(spinner)
        }
        Some(Status::Alternative) | None => line.px(rems(CHECK_ROOM.0 / 2.)).child(text),
    }
}

pub(super) struct Canvas<'a> {
    pub(super) window: &'a Window,
    pub(super) panel: &'a Handle,
    pub(super) in_dialog: bool,
    pub(super) jump: Option<&'a (rho_ui_core::surface::Target, gpui_kit::ScrollHandle)>,
    pub(super) markdown: MarkdownExtensions,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CardPlace {
    Standalone,
    InRow,
    Stretched,
}

fn is_action(node: &Node) -> bool {
    match node {
        Node::Button(_) | Node::Modal(_) => true,
        Node::Stack(stack) if stack.axis == Axis::Horizontal => stack
            .children
            .iter()
            .all(|child| matches!(child.node, Node::Button(_) | Node::Modal(_))),
        _ => false,
    }
}

/// Let a title shrink and wrap beside an icon or action. A wrapping row
/// would break before the title instead. Groups of controls still wrap.
fn is_title_line(stack: &Stack) -> bool {
    let mut text = false;
    let mut icon = false;
    let mut action = false;
    for child in &stack.children {
        if child.weight.is_some() {
            return false;
        }
        match child.node {
            Node::Text(_) if !text => text = true,
            Node::Icon(_) if !icon => icon = true,
            Node::Button(_) | Node::Modal(_) if !action => action = true,
            _ => return false,
        }
    }
    text
}

impl SurfacePanel {
    pub(super) fn render_node(&self, node: &Node, canvas: &Canvas<'_>, cx: &App) -> AnyElement {
        let panel = canvas.panel;
        let child = match node {
            Node::Text(text) => self.render_text(text, canvas, cx),
            // Center the glyph on the first line, not on a wrapped paragraph.
            Node::Icon(icon) => div()
                .flex_shrink_0()
                .h_6()
                .flex()
                .items_center()
                .child(super::icons::status(icon.name.as_deref(), cx))
                .into_any_element(),
            Node::Media(media) => self.render_media(media, Align::Start, canvas, cx),
            Node::Divider(Axis::Vertical) => div()
                .h_full()
                .min_h_4()
                .child(Separator::vertical())
                .into_any_element(),
            Node::Divider(Axis::Horizontal) => Separator::horizontal().into_any_element(),
            Node::Stack(stack) => self.render_stack(stack, CardPlace::Standalone, canvas, cx),
            Node::Card(card) => self.render_card(card, CardPlace::Standalone, canvas, cx),
            Node::Tabs(tabs) => self.render_tabs(tabs, canvas, cx),
            Node::Modal(modal) => self.render_modal(modal, panel, Fit::Label, cx),
            Node::Collapsible(section) => {
                let block = Block::measure(iter::once(section), canvas.window, cx);
                self.render_section(section, &block, canvas, cx)
            }
            Node::Button(button) => self.render_button(button, canvas, Fit::Label, cx),
            Node::CheckBox(checkbox) => self.render_checkbox(checkbox, panel, cx),
            Node::Field(field) => self.render_field(field, cx),
            Node::Choices(choices) => self.render_choices(choices, panel, cx),
            Node::Slider(slider) => self.render_slider(slider, cx),
            Node::Placeholder(placeholder) => {
                let says = match placeholder {
                    Placeholder::Unknown(name) => format!("Unsupported component: {name}"),
                    Placeholder::Missing(name) => format!("Missing component: {name}"),
                    Placeholder::Truncated => "The rest is too large to show".to_owned(),
                };
                h_flex()
                    .gap_2()
                    .items_start()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(Icon::new(Lucide::SquareDashed).small().mt_1())
                    .child(div().min_w_0().child(says))
                    .into_any_element()
            }
        };
        match node {
            Node::Text(t) if !canvas.in_dialog => self.changes.track(
                (
                    &t.target,
                    t.text.clone(),
                    super::changes::Kind::Text(t.style),
                ),
                child,
                cx,
            ),
            _ => child,
        }
    }

    fn render_text(&self, text: &Text, canvas: &Canvas<'_>, cx: &App) -> AnyElement {
        let view =
            crate::decoded::markdown(self.id(Part::Control(&text.target)), text.text.clone())
                .markdown_extensions(canvas.markdown.clone())
                .on_link_click({
                    let panel = canvas.panel.clone();
                    move |url, event, _, cx| {
                        if web_link::opens(event) {
                            emit(&panel, SurfaceEvent::Link(url.to_string()), cx);
                        }
                    }
                })
                .selectable(true);
        match text.style {
            TextStyle::Body => div()
                .min_w_0()
                .text_sm()
                .child(
                    view.style(message_style(cx.theme().font_size, cx))
                        .code_block_actions(code_actions),
                )
                .into_any_element(),
            // A style of its own would override the inherited caption color.
            TextStyle::Caption => div()
                .min_w_0()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(view)
                .into_any_element(),
        }
    }

    fn render_card(
        &self,
        card: &Card,
        place: CardPlace,
        canvas: &Canvas<'_>,
        cx: &App,
    ) -> AnyElement {
        let root = self.framed() == Some(&card.target);
        let group = GroupBox::new().id(self.id(Part::Control(&card.target)));
        let group = if !root && self.framed().is_some() {
            group.fill()
        } else if root {
            group.outline().content_style(
                gpui_kit::StyleRefinement::default().border_color(cx.theme().transparent),
            )
        } else {
            group.outline()
        };
        // A grid stretches Kit's content slot to the height of the tallest
        // card on this line. Its contents can then grow to fill the slot.
        let body = match card.child.as_ref() {
            Node::Stack(stack) => self.render_stack(stack, place, canvas, cx),
            child => self.render_node(child, canvas, cx),
        };
        group
            .when(place == CardPlace::Stretched, |group| {
                group
                    .grid()
                    .flex_grow(1.)
                    .min_w_0()
                    .content_style(gpui_kit::StyleRefinement::default().flex_grow(1.).min_w_0())
            })
            .child(body)
            .when(root, |group| group.children(self.status(cx)))
            .into_any_element()
    }

    fn render_stack(
        &self,
        stack: &Stack,
        place: CardPlace,
        canvas: &Canvas<'_>,
        cx: &App,
    ) -> AnyElement {
        if let Some(receipt) = self.receipt(stack, cx) {
            return receipt;
        }
        let row = stack.axis == Axis::Horizontal;
        let cards = row
            && stack
                .children
                .iter()
                .all(|child| matches!(child.node, Node::Card(_)));
        let layout = if row {
            h_flex()
                .w_full()
                .when(!is_title_line(stack), gpui_kit::Styled::flex_wrap)
                .gap(space::SIBLING)
        } else {
            v_flex()
                .w_full()
                .gap(space::PART)
                .when(place == CardPlace::Stretched, |col| col.flex_grow(1.))
        };
        let layout = match stack.justify {
            Justify::Start | Justify::Stretch => layout,
            Justify::Center => layout.justify_center(),
            Justify::End => layout.justify_end(),
            Justify::SpaceBetween => layout.justify_between(),
            Justify::SpaceAround | Justify::SpaceEvenly => layout.justify_around(),
        };
        let layout = match stack.align {
            Align::Start => layout.items_start(),
            Align::Center => layout.items_center(),
            Align::Stretch if !row || cards => layout.items_stretch(),
            // Line up field boxes with their buttons, but an icon with
            // the first line of the text beside it, even when it wraps.
            Align::Stretch
                if stack
                    .children
                    .iter()
                    .any(|child| matches!(child.node, Node::Icon(_))) =>
            {
                layout.items_start()
            }
            Align::End | Align::Stretch => layout.items_end(),
        };
        let sections = stack.children.iter().filter_map(|child| match &child.node {
            Node::Collapsible(section) => Some(section),
            _ => None,
        });
        // Over all rows, so that a search doesn't change it.
        let block = Block::measure(sections, canvas.window, cx);
        let found = self.find_rows(stack);
        let shown = match &found {
            Some(found) => found.children.clone(),
            None => stack.children.iter().collect(),
        };
        let drawn = layout
            .children(shown.iter().enumerate().map(|(i, &child)| {
                if row {
                    let position = if cards && stack.align == Align::Stretch {
                        CardPlace::Stretched
                    } else {
                        CardPlace::InRow
                    };
                    return self.row_child(child, position, canvas, cx);
                }
                let item = match &child.node {
                    Node::Collapsible(section) => self.render_section(section, &block, canvas, cx),
                    Node::Media(media) => self.render_media(media, stack.align, canvas, cx),
                    node => self.render_node(node, canvas, cx),
                };
                let previous = i.checked_sub(1).map(|prev| &shown[prev].node);
                let gap = match (previous, &child.node) {
                    (None, _)
                    | (Some(Node::Text(_)), Node::Text(_))
                    | (Some(Node::Collapsible(_)), Node::Collapsible(_)) => None,
                    (Some(Node::Divider(_)), _) | (_, Node::Divider(_)) => Some(space::SIBLING),
                    _ => Some(space::GROUP),
                };
                let compact = place == CardPlace::Standalone
                    && stack.align == Align::Stretch
                    && matches!(child.node, Node::Button(_) | Node::Modal(_));
                let footer = place == CardPlace::Stretched
                    && i + 1 == shown.len()
                    && matches!(stack.justify, Justify::Start | Justify::Stretch)
                    && is_action(&child.node);
                div()
                    .min_w_0()
                    .max_w_full()
                    .when_some(gap, gpui_kit::Styled::pt)
                    .when(child.weight.is_some(), |slot| slot.flex_1().min_h_0())
                    .when(
                        matches!(child.node, Node::Collapsible(_) | Node::Media(_)),
                        gpui_kit::Styled::w_full,
                    )
                    .when(compact, gpui_kit::Styled::self_start)
                    .when(footer, gpui_kit::Styled::mt_auto)
                    .child(item)
                    .into_any_element()
            }))
            .into_any_element();
        match &found {
            Some(found) => self.render_search(found, drawn, canvas, cx),
            None => drawn,
        }
    }

    fn row_child(
        &self,
        child: &Child,
        place: CardPlace,
        canvas: &Canvas<'_>,
        cx: &App,
    ) -> AnyElement {
        let (element, least) = match &child.node {
            // Three 10.5 rem cards plus two half-rem gaps fit even inside
            // a 36 rem card's padding and border. Two don't fit at 310 px.
            Node::Card(card) => (self.render_card(card, place, canvas, cx), 10.5),
            node => {
                let item = self.render_node(node, canvas, cx);
                let least = match node {
                    Node::Stack(stack)
                        if child.weight.is_none()
                            && stack
                                .children
                                .iter()
                                .all(|part| matches!(part.node, Node::Text(_) | Node::Icon(_))) =>
                    {
                        0.
                    }
                    Node::Field(_) | Node::Choices(_) | Node::Slider(_) | Node::Stack(_) => 10.,
                    _ if child.weight.is_some() => 10.,
                    _ => return item,
                };
                (item, least)
            }
        };
        v_flex()
            .flex_1()
            .min_w(rems(least))
            .max_w_full()
            .child(element)
            .into_any_element()
    }

    fn render_tabs(&self, tabs: &Tabs, canvas: &Canvas<'_>, cx: &App) -> AnyElement {
        let active = self
            .tabs
            .get(&tabs.target)
            .copied()
            .unwrap_or(0)
            .min(tabs.tabs.len().saturating_sub(1));
        let (picks, picked) = (canvas.panel.clone(), tabs.target.clone());
        let bar = TabBar::new(self.id(Part::Control(&tabs.target)))
            .underline()
            .with_size(design::FIELD)
            .selected_index(active)
            .children(
                tabs.tabs
                    .iter()
                    .map(|tab| Tab::new().label(SharedString::from(tab.title.clone()))),
            )
            .on_click(move |ix, _, cx| {
                let _ = picks.update(cx, |this, cx| {
                    this.tabs.insert(picked.clone(), *ix);
                    cx.notify();
                });
            });
        let body = tabs
            .tabs
            .get(active)
            .and_then(|tab| tab.body.as_ref())
            .map(|body| self.render_node(body, canvas, cx));
        v_flex()
            .w_full()
            .gap_3()
            .child(bar)
            .children(body)
            .into_any_element()
    }

    pub(super) fn render_button(
        &self,
        button: &SurfaceButton,
        canvas: &Canvas<'_>,
        fit: Fit,
        cx: &App,
    ) -> AnyElement {
        let control = &self.controls[&button.target];
        let press = &control.presses[0];
        let status = control.status.get();
        let busy = status == Some(Status::Sending);
        let sent = status == Some(Status::Sent);
        let has_icon = button.label.icon.is_some();

        let kit = Button::new(self.id(Part::Control(&button.target)))
            .with_size(design::FIELD)
            .when(fit == Fit::Share, share_room)
            .track_focus(&press.focus)
            .accessibility_label(if sent {
                format!("{}, sent", button.accessible_name)
            } else {
                button.accessible_name.clone()
            })
            .when_some(button.label.icon.as_deref(), |kit, icon| {
                kit.icon(if sent {
                    check(cx)
                } else {
                    Icon::new(lucide(icon))
                })
            });
        let kit = match button.variant {
            ButtonVariant::Primary => kit.primary(),
            ButtonVariant::Default => kit.outline(),
            ButtonVariant::Borderless => kit.ghost(),
        };
        // A button whose check fails says why where the pointer is.
        let kit = match button.failures.first() {
            Some(failure) => kit.tooltip(failure.message.clone()),
            None => kit,
        };
        // An event that sends what the user entered waits while a field
        // shows what it keeps out of the data model, which would otherwise
        // send the value before it. One that sends none, such as a
        // Cancel's, doesn't wait.
        let action = button
            .action
            .as_ref()
            .filter(|_| !(button.sends_input && self.has_problem()));
        let pressed = action.map(|action| (button.target.clone(), action.clone()));
        let carries = if button.sends_input {
            Carries::Input
        } else {
            Carries::Nothing
        };
        let panel = canvas.panel.clone();
        let disabled = pressed.is_none() || self.stale.is_some() || status.is_some();
        let tint = disabled.then(|| {
            if sent {
                cx.theme().foreground
            } else {
                cx.theme().muted_foreground
            }
        });
        let kit = kit
            .when(!button.label.text.is_empty(), |kit| {
                let ink = self.changes.button_ink(button.target.clone());
                kit.child(button_label(&button.label, fit, status, cx).on_prepaint(ink))
            })
            .loading(busy && has_icon)
            .disabled(disabled)
            .when_some(tint, gpui_kit::Styled::text_color)
            .when_some(pressed, |kit, (target, action)| {
                let (original, press) = (Rc::clone(control), Rc::clone(press));
                kit.on_click(move |event, _, cx| {
                    if !press.counts(event) || !original.is_open(&panel, &target, cx) {
                        return;
                    }
                    let event = SurfaceEvent::Act {
                        target: target.clone(),
                        action: action.clone(),
                        carries,
                    };
                    emit(&panel, event, cx);
                })
            });
        let child = self
            .pointer
            .guard(kit, press, Does::Sends)
            .into_any_element();
        if fit == Fit::Share || canvas.in_dialog {
            child
        } else {
            self.changes.button(button, status, tint, child, cx)
        }
    }
}
