//! Result cards in the conversation. Forms have their own page.

use super::Activation;
use crate::{
    design::{
        BODY, BODY_LINE, GROUP, Icon, PART, SIBLING, SMALL, SMALL_LINE, added, icon, ink, link,
        quiet,
    },
    session::Open,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use nsh_base::{MarkdownOptions, TextViewLinkPressEvent, button, text_view, theme};
use nsh_core::{element::ImageSrc, prelude::*};
use rho_mobile_core::{
    Align, ButtonVariant, ImageFit, ImageRef, ImageSize, Justify, SurfaceButton, SurfaceNode,
    SurfaceTarget, SurfaceWidth,
};
use url::Url;

pub(super) fn draw(
    open: Open,
    node: SurfaceNode,
    press: impl Fn(Activation) + Clone + 'static,
    busy: Option<&SurfaceTarget>,
) -> AnyElement {
    let child = |node| draw(open, node, press.clone(), busy);
    match node {
        SurfaceNode::Text { text, caption } => text_view()
            .markdown(text)
            .options(MarkdownOptions {
                images: false,
                html: false,
                ..Default::default()
            })
            .on_link_press(move |event: &TextViewLinkPressEvent| {
                if let Some(url) = web(&event.url) {
                    press(Activation::Link(url));
                }
            })
            .selectable(true)
            .gap(SIBLING)
            .text_size(if caption { SMALL } else { BODY })
            .line_height(if caption { SMALL_LINE } else { BODY_LINE })
            .text_color(move || if caption { quiet() } else { ink() })
            .into_element(),
        SurfaceNode::Icon { name } => {
            let which = glyph(name.as_deref());
            icon(which, 18.0, move || {
                if which == Icon::Check {
                    added()
                } else {
                    quiet()
                }
            })
            .into_element()
        }
        SurfaceNode::Picture {
            image,
            description,
            fit,
            size,
        } => picture(open, image, description, fit, size),
        SurfaceNode::Media {
            name, link: href, ..
        } => {
            let Some(url) = href.as_deref().and_then(web) else {
                return note(name);
            };
            button()
                .accessibility_label(name.clone())
                .on_press(move || press(Activation::Link(url.clone())))
                .min_h(px(44.0))
                .justify_center()
                .active(|s| s.opacity(0.65))
                .child(text(name).text_color(link).text_size(BODY))
                .into_element()
        }
        SurfaceNode::Divider { vertical } => {
            let rule = view().bg(|| theme().border).self_stretch();
            if vertical {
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
        } => {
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
                if matches!(item.node, SurfaceNode::Divider { .. }) {
                    row = row.child(child(item.node));
                    continue;
                }
                // Wrap at the label's natural width before sharing the spare room.
                let slot = view().max_w_full();
                let slot = match item.width {
                    SurfaceWidth::Fills { share, .. } => slot.flex_grow(share as f32),
                    SurfaceWidth::Own
                        if justify == Justify::Stretch
                            || matches!(item.node, SurfaceNode::Button(_)) =>
                    {
                        slot.flex_grow(1.0)
                    }
                    SurfaceWidth::Own => slot,
                };
                row = row.child(slot.child(child(item.node)));
            }
            row.into_element()
        }
        SurfaceNode::Column { children, align } => aligned(view().gap(GROUP), align)
            .children(children.into_iter().map(child))
            .into_element(),
        SurfaceNode::Card { child: body } => view()
            .p(GROUP)
            .rounded(BODY)
            .bg(|| theme().card)
            .border_1()
            .border_color(|| theme().border)
            .child(child(*body))
            .into_element(),
        SurfaceNode::Button(action) => action_button(action, press, busy),
        SurfaceNode::Placeholder { text } => note(text),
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

fn aligned(group: View, align: Align) -> View {
    match align {
        Align::Start => group.items_start(),
        Align::Center => group.items_center(),
        Align::End => group.items_end(),
        Align::Stretch => group.items_stretch(),
    }
}

fn note(label: String) -> AnyElement {
    text(label)
        .text_size(SMALL)
        .text_color(quiet)
        .into_element()
}

fn web(href: &str) -> Option<String> {
    let url = Url::parse(href).ok()?;
    (matches!(url.scheme(), "http" | "https")
        && url.has_host()
        && url.username().is_empty()
        && url.password().is_none())
    .then(|| url.into())
}

fn glyph(name: Option<&str>) -> Icon {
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

fn action_button(
    action: SurfaceButton,
    press: impl Fn(Activation) + 'static,
    busy: Option<&SurfaceTarget>,
) -> AnyElement {
    let disabled = !action.enabled || busy.is_some();
    let sending = busy == Some(&action.target);
    let primary = action.variant == ButtonVariant::Primary;
    let foreground = move || {
        if primary {
            theme().primary_foreground
        } else {
            ink()
        }
    };
    let mut control = button()
        .accessibility_label(action.accessible_name)
        .disabled(disabled)
        .on_press(move || press(Activation::Press(action.target.clone())))
        .flex_row()
        .gap(SIBLING)
        .items_center()
        .justify_center()
        .min_h(px(44.0))
        .min_w(px(44.0))
        .px(GROUP)
        .py(SIBLING)
        .rounded(GROUP)
        .active(|s| s.opacity(0.65))
        .opacity(if disabled && !sending { 0.5 } else { 1.0_f32 });
    control = match action.variant {
        ButtonVariant::Primary => control.bg(|| theme().primary),
        ButtonVariant::Default => control.border_1().border_color(|| theme().input),
        ButtonVariant::Borderless => control,
    };
    if let Some(name) = action.label.icon.as_deref() {
        control = control.child(icon(glyph(Some(name)), 18.0, foreground));
    }
    let label = if sending {
        "Sending…".into()
    } else {
        action.label.text
    };
    if !label.is_empty() {
        control = control.child(
            text(label)
                .flex_shrink_1()
                .text_size(BODY)
                .text_color(foreground),
        );
    }
    view()
        .gap(PART)
        .child(control)
        .children(
            action
                .failures
                .into_iter()
                .map(|failure| note(failure.message)),
        )
        .into_element()
}

fn picture(
    open: Open,
    reference: ImageRef,
    description: String,
    fit: ImageFit,
    size: ImageSize,
) -> AnyElement {
    let frame = view()
        .max_w_full()
        .rounded(SIBLING)
        .overflow_hidden()
        .bg(|| theme().muted);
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
    frame
        .justify_center()
        .child(dynamic(move || match source.get() {
            Some(src) => image(src)
                .size_full()
                .object_fit(mode)
                .accessibility_label(description.clone())
                .on_error(move |_: &str| source.set(None))
                .into_element(),
            None => note(description.clone()),
        }))
        .into_element()
}
