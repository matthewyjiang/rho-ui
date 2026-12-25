use crate::{design::space, keys::in_page, segmented};
use gpui_kit::component::{
    alert::Alert,
    button::{Button, ButtonVariants as _},
    checkbox::Checkbox,
    dialog::DialogFooter,
    h_flex, v_flex, WindowExt as _,
};
use gpui_kit::{base::TestSupportExt as _, InteractiveElement as _};
use gpui_kit::{
    div, rems, ClickEvent, Context, IntoElement, ParentElement as _, Render, Styled as _, Window,
};

use super::{Export, Includes, Phase};
use gpui_kit::component::Disableable as _;
use rho_ui_core::transcript_file::Format;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Preset {
    Conversation,
    Full,
    Custom(Includes),
}
impl Preset {
    pub(super) fn fields(self) -> Includes {
        match self {
            Self::Conversation => Includes {
                images: true,
                tools_and_diffs: false,
                timestamps: false,
            },
            Self::Full => Includes {
                images: true,
                tools_and_diffs: true,
                timestamps: true,
            },
            Self::Custom(fields) => fields,
        }
    }
}
fn label(text: &'static str) -> impl IntoElement {
    div().w(rems(4.)).flex_none().text_sm().child(text)
}
impl Render for Export {
    fn render(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        use Format::{Html, Json, Markdown};
        use Preset::{Conversation, Custom, Full};
        let editable = matches!(self.phase, Phase::Ready(_));
        let fields = self.preset.fields();
        let formats = segmented::group(
            "formats",
            "Format",
            [(Html, "HTML"), (Markdown, "Markdown"), (Json, "JSON")].map(|(value, name)| {
                segmented::item(
                    name,
                    name,
                    (value, self.format),
                    editable.then(|| {
                        cx.listener(move |form, _: &ClickEvent, _, cx| {
                            form.edit(cx, |f| f.format = value);
                        })
                    }),
                    window,
                    cx,
                )
            }),
        );
        let presets = segmented::group(
            "presets",
            "Preset",
            [
                (Conversation, "Conversation only"),
                (Full, "Full transcript"),
                (Custom(fields), "Custom"),
            ]
            .map(|(value, name)| {
                segmented::item(
                    name,
                    name,
                    (value, self.preset),
                    editable.then(|| {
                        cx.listener(move |form, _: &ClickEvent, _, cx| {
                            form.edit(cx, |f| f.preset = value);
                        })
                    }),
                    window,
                    cx,
                )
            }),
        );
        let check = |name: &'static str, field: fn(&mut Includes) -> &mut bool| {
            let mut selected = fields;
            Checkbox::new(name)
                .label(name)
                .disabled(!editable)
                .checked(*field(&mut selected))
                .on_click(cx.listener(move |form, checked: &bool, _, cx| {
                    let mut include = form.preset.fields();
                    *field(&mut include) = *checked;
                    form.edit(cx, |f| f.preset = Custom(include));
                }))
        };
        let checks = [
            check("Images", |i| &mut i.images),
            check("Tool calls and diffs", |i| &mut i.tools_and_diffs),
            check("Timestamps", |i| &mut i.timestamps),
        ];
        let error = match &self.phase {
            Phase::Ready(Some(message)) => Some(Alert::error("export-alert", message.clone())),
            Phase::Invalidated => Some(Alert::error(
                "export-alert",
                "Session changed. Reopen Export conversation.",
            )),
            _ => None,
        };
        v_flex()
            .gap_4()
            .child(
                h_flex()
                    .gap(space::SIBLING)
                    .child(label("Format"))
                    .child(formats),
            )
            .child(
                h_flex()
                    .flex_wrap()
                    .gap(space::SIBLING)
                    .child(label("Preset"))
                    .child(presets),
            )
            .child(
                h_flex()
                    .items_start()
                    .gap(space::SIBLING)
                    .child(label("Include"))
                    .child(v_flex().gap(space::SIBLING).children(checks)),
            )
            .children(error.map(|alert| div().id("export-error").test_support().child(alert)))
            .child(self.actions(cx))
    }
}

impl Export {
    fn edit(&mut self, cx: &mut Context<'_, Self>, apply: impl FnOnce(&mut Self)) {
        if matches!(self.phase, Phase::Ready(_)) {
            apply(self);
            self.phase = Phase::Ready(None);
            cx.notify();
        }
    }

    fn actions(&self, cx: &Context<'_, Self>) -> DialogFooter {
        let busy = matches!(self.phase, Phase::Saving { .. } | Phase::Publishing);
        let cancel = Button::new("export-cancel")
            .outline()
            .disabled(!self.dismissible())
            .label("Cancel")
            .on_click(cx.listener(|form, _, w, cx| {
                if form.dismissible() {
                    form.phase = Phase::Closed;
                    w.close_dialog(cx);
                }
            }));
        let save = Button::new("export-save")
            .primary()
            .disabled(!matches!(self.phase, Phase::Ready(_)))
            .label(match (busy, in_page(cx)) {
                (true, _) => "Saving…",
                (false, true) => "Save",
                (false, false) => "Save As…",
            })
            .on_click(cx.listener(|form, _, w, cx| form.submit(w, cx)));
        DialogFooter::new().child(cancel).child(save)
    }
}
