//! What a panel draws for each node of its tree.

use std::rc::Rc;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    group_box::{GroupBox, GroupBoxVariants as _},
    h_flex,
    separator::Separator,
    spinner::Spinner,
    tab::{Tab, TabBar},
    text::MarkdownExtensions,
    v_flex, ActiveTheme as _, Disableable as _, Icon, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, rems, AnyElement, App, IntoElement, ParentElement as _, SharedString, Styled as _,
};
use rho_ui_core::surface::{
    Align, Axis, Button as SurfaceButton, ButtonVariant, Card, Child, Justify, Node, Placeholder,
    Stack, Tabs, Text, TextStyle,
};

use super::{
    answers::Status, emit, icons::lucide, Carries, Handle, Part, SurfaceEvent, SurfacePanel,
};
use crate::{
    design::{self, space},
    status_mark::{Mark, StatusMark},
    transcript::{code_actions, message_style},
    web_link,
};

pub(super) struct Canvas<'a> {
    pub(super) panel: &'a Handle,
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
        match node {
            Node::Text(text) => self.render_text(text, canvas, cx),
            // Center the glyph on the first line, not on a wrapped paragraph.
            Node::Icon(icon) => div()
                .flex_shrink_0()
                .h_6()
                .flex()
                .items_center()
                .child(
                    Icon::new(icon.name.as_deref().map_or(Lucide::SquareDashed, lucide))
                        .small()
                        .text_color(match icon.name.as_deref() {
                            Some("error") => cx.theme().danger,
                            Some("warning") => cx.theme().warning,
                            Some("check") => cx.theme().success,
                            _ => cx.theme().muted_foreground,
                        }),
                )
                .into_any_element(),
            Node::Media(media) => self.render_media(media, panel, cx),
            Node::Divider(Axis::Vertical) => div()
                .h_full()
                .min_h_4()
                .child(Separator::vertical())
                .into_any_element(),
            Node::Divider(Axis::Horizontal) => Separator::horizontal().into_any_element(),
            Node::Stack(stack) => self.render_stack(stack, CardPlace::Standalone, canvas, cx),
            Node::Card(card) => self.render_card(card, CardPlace::Standalone, canvas, cx),
            Node::Tabs(tabs) => self.render_tabs(tabs, canvas, cx),
            Node::Modal(modal) => self.render_modal(modal, panel),
            Node::Button(button) => self.render_button(button, panel, cx),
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
        layout
            .children(stack.children.iter().enumerate().map(|(i, child)| {
                if row {
                    let position = if cards && stack.align == Align::Stretch {
                        CardPlace::Stretched
                    } else {
                        CardPlace::InRow
                    };
                    return self.row_child(child, position, canvas, cx);
                }
                let item = self.render_node(&child.node, canvas, cx);
                let previous = i.checked_sub(1).map(|prev| &stack.children[prev].node);
                let gap = match (previous, &child.node) {
                    (None, _) | (Some(Node::Text(_)), Node::Text(_)) => None,
                    (Some(Node::Divider(_)), _) | (_, Node::Divider(_)) => Some(space::SIBLING),
                    _ => Some(space::GROUP),
                };
                let compact = place == CardPlace::Standalone
                    && stack.align == Align::Stretch
                    && matches!(child.node, Node::Button(_) | Node::Modal(_));
                let footer = place == CardPlace::Stretched
                    && i + 1 == stack.children.len()
                    && matches!(stack.justify, Justify::Start | Justify::Stretch)
                    && is_action(&child.node);
                div()
                    .min_w_0()
                    .when_some(gap, gpui_kit::Styled::pt)
                    .when(child.weight.is_some(), |slot| slot.flex_1().min_h_0())
                    .when(compact, gpui_kit::Styled::self_start)
                    .when(footer, gpui_kit::Styled::mt_auto)
                    .child(item)
                    .into_any_element()
            }))
            .into_any_element()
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

    fn render_button(&self, button: &SurfaceButton, panel: &Handle, cx: &App) -> AnyElement {
        let control = &self.buttons[&button.target];
        let status = control.status.get();
        let busy = status == Some(Status::Sending);
        let sent = status == Some(Status::Sent);
        let has_icon = button.label.icon.is_some();
        let kit = Button::new(self.id(Part::Control(&button.target)))
            .with_size(design::FIELD)
            .track_focus(&control.focus)
            .accessibility_label(if sent {
                format!("{}, sent", button.accessible_name)
            } else {
                button.accessible_name.clone()
            })
            .when(!button.label.text.is_empty(), |kit| {
                // Kit adds a slot for the spinner if no icon preceded the label.
                // Instead let the label keep the same space while we send.
                if busy && !has_icon {
                    kit.child(
                        h_flex()
                            .relative()
                            .justify_center()
                            .child(div().opacity(0.).child(button.label.text.clone()))
                            .child(
                                h_flex()
                                    .absolute()
                                    .inset_0()
                                    .justify_center()
                                    .child(Spinner::new().small()),
                            ),
                    )
                } else {
                    kit.label(button.label.text.clone())
                }
            })
            .when_some(button.label.icon.as_deref(), |kit, icon| {
                kit.icon(Icon::new(lucide(icon)))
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
        let panel = panel.clone();
        let disabled = pressed.is_none() || self.stale.is_some() || status.is_some();
        let kit = kit
            .loading(busy && has_icon)
            .disabled(disabled)
            .when(disabled, |button| {
                button.text_color(cx.theme().muted_foreground)
            })
            .when_some(pressed, |kit, (target, action)| {
                let original = Rc::clone(control);
                kit.on_click(move |event, _, cx| {
                    if matches!(event, gpui_kit::ClickEvent::Mouse(_)) && !original.down.take() {
                        return;
                    }
                    // A second event can arrive before the disabled button paints.
                    if original.status.get().is_some()
                        || !panel.upgrade().is_some_and(|panel| {
                            panel
                                .read(cx)
                                .buttons
                                .get(&target)
                                .is_some_and(|current| Rc::ptr_eq(current, &original))
                        })
                    {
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
        let guarded = self.pointer.guard(kit, control);
        if sent {
            // Half the mark fits in Kit's 10 px beside a label, and half in
            // the gap to the next button.
            StatusMark::new(guarded, Mark::Icon(Lucide::Check, cx.theme().primary))
                .overhang(space::SIBLING)
                .into_any_element()
        } else {
            guarded.into_any_element()
        }
    }
}
