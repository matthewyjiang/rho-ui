use super::{Hold, navigation::Search};
use crate::{
    bubble::chat_frame,
    design::{Icon, icon, ink, quiet},
    session::Open,
    transcript,
};
use nsh_base::{button, theme};
use nsh_core::prelude::*;
use rho_ui_core::chat::{AboutAuthor, PromptAbout, quote_text};

struct Preview {
    name: String,
    words: String,
}

impl Preview {
    fn new(open: Open, about: &PromptAbout) -> Self {
        let name = if about.author == AboutAuthor::Person {
            "You".into()
        } else {
            computed(move || super::header(open).map_or_else(|| "Bot".into(), |h| h.name)).get()
        };
        Self {
            name,
            words: quote_text(&about.text),
        }
    }

    fn line(self, size: f32, height: f32, lines: u32) -> impl IntoElement {
        text("")
            .text_size(px(size))
            .line_height(px(height))
            .number_of_lines(lines)
            .text_color(quiet)
            .child(
                text(self.name)
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(ink),
            )
            .child(text(format!("  {}", self.words)))
    }
}

pub(crate) fn height(open: Open) -> Points {
    if open.reply.with(Option::is_some) {
        px(44.).max(px(20.) * font_scale() + px(12.))
    } else {
        px(0.)
    }
}

pub(crate) fn draft(open: Open) -> impl IntoElement {
    dynamic(move || {
        let reply = open.reply.get()?;
        let preview = Preview::new(open, reply.about());
        Some(
            view()
                .min_h(move || height(open))
                .pl(px(16.))
                .pr(px(2.))
                .flex_row()
                .items_center()
                .child(icon(Icon::Reply, 16., quiet))
                .child(
                    view()
                        .ml(px(7.))
                        .mr(px(4.))
                        .flex_1()
                        .child(preview.line(14., 20., 1)),
                )
                .child(
                    button()
                        .size(px(44.))
                        .items_center()
                        .justify_center()
                        .focusable(false)
                        .accessibility_label("Cancel reply")
                        .disabled(move || open.editor_locked())
                        .on_press(move || {
                            open.edit_reply(None);
                        })
                        .child(image(asset!("icons/x.svg")).size(px(18.)).tint_color(quiet)),
                ),
        )
    })
}

pub(super) fn sent(
    open: Open,
    hold: Hold,
    body: String,
    about: Option<PromptAbout>,
) -> (Option<AnyElement>, Option<AnyElement>) {
    let Some(about) = about else {
        return (
            None,
            (!body.is_empty()).then(|| {
                transcript::sending::aimed(chat_frame(true))
                    .child(transcript::personal(body))
                    .into_element()
            }),
        );
    };
    let preview = Preview::new(open, &about);
    let search = use_context::<Search>();
    let quote = view()
        .self_start()
        .max_w_full()
        .px(px(10.))
        .py(px(6.))
        .rounded(px(10.))
        .bg(|| theme().background)
        .role(AccessibilityRole::Button)
        .label(format!("{} {}", preview.name, preview.words))
        .hit_slop(EdgeInsets {
            top: px(7.),
            bottom: px(7.),
            ..Default::default()
        })
        .on_press(move || {
            if let Some(search) = search {
                search.find(about.message.clone());
            }
        })
        .on_press_down(move || hold.press(true))
        .on_press_up(move || hold.press(false))
        .on_long_press(move || hold.show())
        .child(preview.line(13., 18., 2));
    let frame = chat_frame(true)
        .px(px(10.))
        .pt(px(10.))
        .gap(px(7.))
        .child(quote);
    if body.is_empty() {
        (Some(frame.into_element()), None)
    } else {
        (
            None,
            Some(
                frame
                    .child(view().px(px(4.)).child(transcript::personal(body)))
                    .into_element(),
            ),
        )
    }
}
