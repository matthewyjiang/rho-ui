//! Result cards in the conversation. Forms have their own page.

use super::{
    Activation, Live,
    page::{actions, word_width},
};
use crate::{
    controls::page_width,
    design::{
        BODY, BODY_LINE, CONTENT_WIDTH, GROUP, Icon, PART, ROW, SIBLING, SMALL, SMALL_LINE, added,
        chat_fill, icon, ink, link, link_on, on_primary, quiet,
    },
    transcript::{allowed_link, filled_markdown, filled_parts, markdown_view, still},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use nsh_base::{MarkdownOptions, TextViewLinkPressEvent, button, theme};
use nsh_core::{element::ImageSrc, prelude::*};
use rho_mobile_core::{
    Align, ButtonVariant, ImageFit, ImageRef, ImageSize, Justify, SurfaceButton, SurfaceChild,
    SurfaceNode, SurfaceTarget, SurfaceWidth,
};

/// What a part stands on.
#[derive(Clone, Copy, PartialEq)]
enum Ground {
    /// A form's page.
    Form,
    /// The transcript's column.
    Column,
    /// A card's own fill.
    Block,
}

/// Where a part stands, which decides how it looks.
#[derive(Clone, Copy)]
pub(super) struct Place<'a> {
    ground: Ground,
    /// The text that names the block.
    title: Option<&'a SurfaceNode>,
    /// The one button that stands out. Any other primary one looks like the
    /// rest.
    strong: Option<&'a SurfaceTarget>,
}

impl Place<'_> {
    pub(super) const FORM: Self = Self {
        ground: Ground::Form,
        title: None,
        strong: None,
    };
}

/// A card as it stands in the conversation.
pub(super) fn card(live: &Live, root: &SurfaceNode) -> AnyElement {
    if !has_card(root) {
        return block(live, root);
    }
    let parts = leaves(root, false);
    let place = Place {
        ground: Ground::Column,
        title: None,
        strong: strong(&parts),
    };
    draw(live, root, place)
}

/// `node` in a fill of its own. Words alone get none: they could be taken for
/// a message.
fn block(live: &Live, node: &SurfaceNode) -> AnyElement {
    let parts = leaves(node, true);
    let filled = parts
        .iter()
        .any(|part| matches!(part, SurfaceNode::Button(_) | SurfaceNode::Picture { .. }));
    if !filled {
        let place = Place {
            ground: Ground::Column,
            ..Place::FORM
        };
        return draw(live, node, place);
    }
    provide_context(filled_parts());
    let title = parts
        .iter()
        .position(|part| matches!(part, SurfaceNode::Text { caption: false, .. }))
        .filter(|&at| at + 1 < parts.len())
        .map(|at| parts[at])
        .filter(
            |part| matches!(part, SurfaceNode::Text { text, .. } if !text.trim().contains('\n')),
        );
    let place = Place {
        ground: Ground::Block,
        title,
        strong: strong(&parts),
    };
    view()
        .w_full()
        .p(ROW)
        .rounded(px(22.))
        .bg(chat_fill)
        .child(draw(live, node, place))
        .into_element()
}

fn has_card(node: &SurfaceNode) -> bool {
    match node {
        SurfaceNode::Card { .. } => true,
        SurfaceNode::Column { children, .. } => children.iter().any(has_card),
        SurfaceNode::Row { children, .. } => children.iter().any(|child| has_card(&child.node)),
        _ => false,
    }
}

/// The parts of `node` that hold no others, in order, without those in cards
/// unless `cards`.
pub(super) fn leaves(node: &SurfaceNode, cards: bool) -> Vec<&SurfaceNode> {
    match node {
        SurfaceNode::Column { children, .. } => {
            children.iter().flat_map(|n| leaves(n, cards)).collect()
        }
        SurfaceNode::Row { children, .. } => children
            .iter()
            .flat_map(|child| leaves(&child.node, cards))
            .collect(),
        SurfaceNode::Card { child } if cards => leaves(child, cards),
        SurfaceNode::Card { .. } => Vec::new(),
        leaf => vec![leaf],
    }
}

fn strong<'a>(parts: &[&'a SurfaceNode]) -> Option<&'a SurfaceTarget> {
    parts.iter().find_map(|part| match part {
        SurfaceNode::Button(b) if b.variant == ButtonVariant::Primary => Some(&b.target),
        _ => None,
    })
}

pub(super) fn draw(live: &Live, node: &SurfaceNode, place: Place<'_>) -> AnyElement {
    match node {
        SurfaceNode::Text { text, caption } => {
            let title = place.title.is_some_and(|title| std::ptr::eq(title, node));
            words(live, text, *caption, title, place.ground)
        }
        SurfaceNode::Icon { name } => {
            let which = glyph(name.as_deref());
            // As high as a line, so that it is level with words beside it.
            view()
                .h(|| BODY_LINE * font_scale())
                .justify_center()
                .child(icon(which, 18.0, move || {
                    if which == Icon::Check {
                        added()
                    } else {
                        quiet()
                    }
                }))
                .into_element()
        }
        SurfaceNode::Picture {
            image,
            description,
            fit,
            size,
        } => picture(live, image.clone(), description, *fit, *size, place.ground),
        SurfaceNode::Media {
            name, link: href, ..
        } => {
            let Some(url) = href.as_deref().and_then(allowed_link) else {
                return note(name.clone()).into_element();
            };
            let live = live.clone();
            let filled = place.ground == Ground::Block;
            button()
                .accessibility_label(name.clone())
                .on_press(move || live.link(url.clone()))
                .min_h(px(44.0))
                .justify_center()
                .active(|s| s.opacity(0.65))
                .child(
                    text(name.clone())
                        .text_color(move || if filled { link_on(chat_fill()) } else { link() })
                        .text_size(BODY)
                        .line_height(BODY_LINE)
                        .underline(),
                )
                .into_element()
        }
        SurfaceNode::Divider { vertical } => {
            let rule = view().bg(|| theme().border).self_stretch();
            if *vertical {
                rule.w(px(1.0))
            } else {
                rule.h(px(1.0))
            }
            .into_element()
        }
        SurfaceNode::Row {
            children,
            justify,
            align,
        } => row(live, children, *justify, *align, place),
        SurfaceNode::Column { children, align } => {
            let mut column = aligned(view(), *align);
            let mut previous = None;
            for child in children {
                let above = previous.map_or(px(0.), |previous| space(previous, child, place));
                previous = Some(child);
                column = column.child(
                    view()
                        .mt(above)
                        .max_w_full()
                        .when(stretches(child), |slot| slot.self_stretch())
                        .child(draw(live, child, place)),
                );
            }
            column.into_element()
        }
        SurfaceNode::Card { child } if place.ground == Ground::Block => draw(live, child, place),
        SurfaceNode::Card { child } => block(live, child),
        SurfaceNode::Button(action) => {
            let look = look(action, place);
            let (live, target) = (live.clone(), action.target.clone());
            dynamic(move || {
                let (action, revision) = live.button(&target)?;
                Some(action_button(&live, action, revision, look))
            })
            .into_element()
        }
        SurfaceNode::Placeholder { text } => note(text.clone()).into_element(),
        SurfaceNode::Tabs { .. }
        | SurfaceNode::Collapsible { .. }
        | SurfaceNode::Modal { .. }
        | SurfaceNode::CheckBox { .. }
        | SurfaceNode::Field(_)
        | SurfaceNode::Moment { .. }
        | SurfaceNode::Choices { .. }
        | SurfaceNode::Slider { .. } => view().into_element(),
    }
}

/// The room between two parts under each other.
fn space(previous: &SurfaceNode, next: &SurfaceNode, place: Place<'_>) -> Points {
    let is_card = |node: &SurfaceNode| matches!(node, SurfaceNode::Card { .. });
    let named = place
        .title
        .is_some_and(|title| std::ptr::eq(title, previous));
    if actions(next) {
        if actions(previous) { SIBLING } else { ROW }
    } else if place.ground == Ground::Block && (is_card(previous) || is_card(next)) {
        ROW
    } else if named && matches!(next, SurfaceNode::Text { caption: true, .. }) {
        PART
    } else {
        GROUP
    }
}

/// Whether `node` is as wide as its column, however that aligns the others.
fn stretches(node: &SurfaceNode) -> bool {
    matches!(node, SurfaceNode::Row { .. }) && actions(node)
        || matches!(
            node,
            SurfaceNode::Card { .. }
                | SurfaceNode::Divider { .. }
                | SurfaceNode::Picture {
                    size: ImageSize::LargeFeature | ImageSize::Header,
                    ..
                }
        )
}

fn words(live: &Live, text: &str, caption: bool, title: bool, ground: Ground) -> AnyElement {
    let text = if title { unmarked(text) } else { text };
    let text = still(text.to_owned());
    let live = live.clone();
    let body = if ground == Ground::Block {
        filled_markdown(text, chat_fill)
    } else {
        markdown_view(text)
    };
    body.options(MarkdownOptions {
        images: false,
        html: false,
        ..Default::default()
    })
    .on_link_press(move |event: &TextViewLinkPressEvent| {
        if let Some(url) = allowed_link(&event.url) {
            live.link(url);
        }
    })
    .selectable(true)
    .gap(SIBLING)
    .text_size(if caption { SMALL } else { BODY })
    .line_height(if caption { SMALL_LINE } else { BODY_LINE })
    .when(title, |body| body.font_weight(FontWeight::SEMIBOLD))
    .text_color(move || if caption { quiet() } else { ink() })
    .into_element()
}

/// `title` without the signs that make it a heading.
fn unmarked(title: &str) -> &str {
    let title = title.trim();
    let rest = title.trim_start_matches('#');
    if rest.starts_with(' ') {
        rest.trim_start()
    } else {
        title
    }
}

fn row(
    live: &Live,
    children: &[SurfaceChild],
    justify: Justify,
    align: Align,
    place: Place<'_>,
) -> AnyElement {
    let buttons: Vec<&SurfaceButton> = children
        .iter()
        .filter_map(|child| match &child.node {
            SurfaceNode::Button(button) => Some(button),
            _ => None,
        })
        .collect();
    let only_buttons = buttons.len() == children.len();
    if only_buttons && let [first, second] = buttons[..] {
        let drawn = children
            .iter()
            .map(|child| draw(live, &child.node, place))
            .collect();
        return pair(first, second, drawn, place);
    }
    let align = match align {
        Align::Stretch if !buttons.is_empty() && !only_buttons => Align::Center,
        align => align,
    };
    let row = aligned(view().flex_row().flex_wrap().gap(SIBLING), align);
    let mut row = match justify {
        Justify::Start | Justify::Stretch => row.justify_start(),
        Justify::End => row.justify_end(),
        Justify::Center => row.justify_center(),
        Justify::SpaceBetween => row.justify_between(),
        Justify::SpaceAround => row.justify_around(),
        Justify::SpaceEvenly => row.justify_evenly(),
    };
    for item in children {
        let part = draw(live, &item.node, place);
        if matches!(item.node, SurfaceNode::Divider { .. }) {
            row = row.child(part);
            continue;
        }
        // Wrap at the label's natural width before sharing the spare room.
        let slot = view().max_w_full();
        let slot = match item.width {
            SurfaceWidth::Fills { share, .. } => slot.flex_grow(share as f32),
            SurfaceWidth::Own if justify == Justify::Stretch || only_buttons => slot.flex_grow(1.0),
            SurfaceWidth::Own => slot,
        };
        row = row.child(slot.child(part));
    }
    row.into_element()
}

/// Two buttons of one width, side by side if the words of both fit, else
/// under each other with the strong one on top.
fn pair(
    first: &SurfaceButton,
    second: &SurfaceButton,
    drawn: Vec<AnyElement>,
    place: Place<'_>,
) -> AnyElement {
    let (left, right) = (word_width(first), word_width(second));
    let second_leads = place.strong == Some(&second.target);
    let filled = place.ground == Ground::Block;
    let measured = signal(None::<Points>);
    let beside = computed(move || {
        let room = measured.get().unwrap_or_else(|| {
            let column = page_width().min(CONTENT_WIDTH);
            if filled { column - ROW * 2. } else { column }
        });
        left().max(right()) * 2. + SIBLING <= room
    });
    view()
        .gap(SIBLING)
        .on_layout(move |bounds: &Bounds<Points>| measured.set(Some(bounds.size.width)))
        .style_when(move || beside.get(), |s| s.flex_row().items_start())
        .style_when(
            move || second_leads && !beside.get(),
            |s| s.flex_col_reverse(),
        )
        .children(drawn.into_iter().map(|button| {
            view()
                .style_when(move || beside.get(), |s| s.flex_1().min_w(px(0.)))
                .child(button)
        }))
        .into_element()
}

fn aligned(group: View, align: Align) -> View {
    match align {
        Align::Start => group.items_start(),
        Align::Center => group.items_center(),
        Align::End => group.items_end(),
        Align::Stretch => group.items_stretch(),
    }
}

fn note(label: String) -> Text {
    text(label)
        .text_size(SMALL)
        .line_height(SMALL_LINE)
        .text_color(quiet)
}

pub(super) fn glyph(name: Option<&str>) -> Icon {
    match name.unwrap_or_default() {
        "check" | "checkCircle" | "done" => Icon::Check,
        "close" | "cancel" | "error" => Icon::Failed,
        "edit" => Icon::Edit,
        "search" => Icon::Search,
        "settings" => Icon::Settings,
        "send" | "arrowUpward" => Icon::Send,
        "visibility" => Icon::Read,
        "chevronRight" | "arrowForward" => Icon::Folded,
        "chevronLeft" | "arrowBack" => Icon::Back,
        "expandMore" => Icon::Open,
        "language" | "public" => Icon::Fetch,
        "shield" | "security" => Icon::Shield,
        _ => Icon::Other,
    }
}

/// How a button stands out from what it is on.
#[derive(Clone, Copy)]
enum Look {
    Strong,
    /// On a fill that differs from its ground.
    Filled(fn() -> AdaptiveColor),
    Outlined,
    Plain,
}

fn look(action: &SurfaceButton, place: Place<'_>) -> Look {
    let primary = action.variant == ButtonVariant::Primary;
    match place.ground {
        _ if action.variant == ButtonVariant::Borderless => Look::Plain,
        Ground::Form if primary => Look::Strong,
        Ground::Form => Look::Outlined,
        _ if place.strong == Some(&action.target) => Look::Strong,
        _ if place.strong.is_some() => Look::Plain,
        Ground::Block => Look::Filled(|| theme().background),
        Ground::Column => Look::Filled(chat_fill),
    }
}

fn action_button(
    live: &Live,
    action: SurfaceButton,
    revision: u64,
    look: Look,
) -> impl IntoElement + use<> {
    let pending = live.pending();
    let sending = pending.as_ref() == Some(&action.target);
    let disabled = !action.enabled || pending.is_some();
    let (color, weight): (fn() -> AdaptiveColor, _) = if matches!(look, Look::Strong) {
        (on_primary, FontWeight::SEMIBOLD)
    } else {
        (ink, FontWeight::MEDIUM)
    };
    let word = move |label: String| {
        text(label)
            .text_size(BODY)
            .line_height(BODY_LINE)
            .font_weight(weight)
            .text_color(color)
            .text_center()
    };
    let label = action.label.text;
    // Its words keep their room while it sends, so that nothing moves.
    let content = view()
        .flex_row()
        .items_center()
        .justify_center()
        .gap(SIBLING)
        .opacity(if sending { 0. } else { 1.0_f32 })
        .children((action.label.icon.as_deref()).map(|name| icon(glyph(Some(name)), 18.0, color)))
        .children((!label.is_empty()).then(|| word(label).flex_shrink_1()));
    let press = live.press(revision);
    let target = action.target;
    let control = button()
        .accessibility_label(if sending {
            "Sending…".to_owned()
        } else {
            action.accessible_name
        })
        .disabled(disabled)
        .on_press(move || press(Activation::Press(target.clone())))
        .justify_center()
        .min_h(px(48.))
        .min_w(px(48.))
        .px(ROW)
        .py(px(13.))
        .rounded(px(14.))
        .active(|s| s.opacity(0.65))
        .opacity(if disabled && !sending { 0.5 } else { 1.0_f32 })
        .child(content)
        .children(sending.then(|| {
            view()
                .absolute()
                .top_0()
                .bottom_0()
                .left_0()
                .right_0()
                .px(PART)
                .justify_center()
                .child(
                    word("Sending…".to_owned())
                        .number_of_lines(1)
                        .shrink_to_fit(0.5),
                )
        }));
    let control = match look {
        Look::Strong => control.bg(|| theme().primary),
        Look::Filled(fill) => control.bg(fill),
        Look::Outlined => control.border_1().border_color(|| theme().input),
        Look::Plain => control,
    };
    view().gap(PART).child(control).children(
        action
            .failures
            .into_iter()
            .map(|failure| note(failure.message)),
    )
}

fn picture(
    live: &Live,
    reference: ImageRef,
    description: &str,
    fit: ImageFit,
    size: ImageSize,
    ground: Ground,
) -> AnyElement {
    let open = live.open;
    let small = matches!(size, ImageSize::Icon | ImageSize::Avatar);
    let frame = view()
        .max_w_full()
        .rounded(if small { PART } else { GROUP })
        .overflow_hidden()
        .bg(move || {
            if ground == Ground::Block {
                theme().background
            } else {
                chat_fill()
            }
        });
    let frame = match size {
        ImageSize::Icon => frame.size(px(20.0)),
        ImageSize::Avatar => frame.size(px(20.0)).rounded_full(),
        ImageSize::SmallFeature => frame.w(px(128.0)).aspect_ratio(1.6),
        ImageSize::MediumFeature => frame.w(px(256.0)).aspect_ratio(1.6),
        ImageSize::LargeFeature => frame.w_full().aspect_ratio(1.6),
        ImageSize::Header => frame.w_full().aspect_ratio(3.6),
    };
    let mode = match fit {
        ImageFit::Contain => ResizeMode::Contain,
        ImageFit::Cover => ResizeMode::Cover,
        ImageFit::Fill => ResizeMode::Stretch,
        ImageFit::None => ResizeMode::Center,
        ImageFit::ScaleDown => ResizeMode::ScaleDown,
    };
    let source = signal(None);
    let (machine, session) = open.target.get();
    spawn(async move {
        if let Ok(bytes) = open.client.get().image(&machine, &session, reference).await {
            let mut uri = String::from("data:application/octet-stream;base64,");
            STANDARD.encode_string(bytes, &mut uri);
            source.set(Some(ImageSrc::from(uri)));
        }
    });
    let description = description.to_owned();
    frame
        .label(description.to_owned())
        .justify_center()
        .child(dynamic(move || match source.get() {
            Some(src) => image(src)
                .size_full()
                .object_fit(mode)
                .on_error(move |_: &str| source.set(None))
                .into_element(),
            // Words have no room in the small ones.
            None if small => view().into_element(),
            None => note(description.clone())
                .px(GROUP)
                .text_center()
                .into_element(),
        }))
        .into_element()
}
