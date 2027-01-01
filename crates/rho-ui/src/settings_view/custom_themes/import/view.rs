//! The Import dialog's body: where the file goes, the theme it holds or why
//! it doesn't read, the paste field, and the buttons.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    alert::Alert,
    button::{Button, ButtonVariants as _},
    h_flex, v_flex, ActiveTheme as _, Disableable as _, Icon, Sizable as _, StyledExt as _,
    ThemeConfig, WindowExt as _,
};
use gpui_kit::{
    div, rems, AnyElement, Context, ExternalPaths, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, Styled as _, Window,
};

use std::rc::Rc;

use super::thumbnail::{thumbnail, THUMB_ASPECT};
use super::{Check, Import};
use crate::design::{ghost_on_secondary, space, TOOL};
use crate::themes::{CustomText, Look};
use crate::typed::{textarea, OnRestart};

/// The preview width alongside the imported file name.
const PREVIEW_REMS: f32 = 6.;

impl Render for Import {
    fn render(&mut self, _: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let reads = matches!(self.check, Check::Reads { .. });
        let source = match &self.file {
            None => self.drop_zone(cx),
            Some(file) => self.picked(file, cx),
        };
        let paste = self.file.is_none().then(|| self.paste_field(cx));
        let on_drop = cx.listener(|this, paths: &ExternalPaths, _, cx| {
            this.dropped(paths.paths(), cx);
        });
        let add = cx.listener(|this, _, window, cx| this.add(window, cx));
        let theme = cx.theme();
        // Raw GPUI: Kit has no drop target.
        let target = div()
            .id("theme-drop")
            .test_support()
            .rounded(theme.radius_lg)
            .border_1()
            .border_color(theme.transparent)
            .drag_over::<ExternalPaths>(|style, _, _, cx| style.border_color(cx.theme().ring))
            .on_drop(on_drop)
            .child(source);
        v_flex()
            .gap(space::GROUP)
            .child(target)
            .children(paste)
            .children(self.trouble.clone().map(|trouble| {
                div()
                    .id("import-trouble-notice")
                    .test_support()
                    .child(Alert::error("import-trouble", trouble).small())
            }))
            .child(
                gpui_kit::component::dialog::DialogFooter::new()
                    .child(
                        Button::new("cancel-import")
                            .outline()
                            .label("Cancel")
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("add-theme")
                            .primary()
                            .label("Add theme")
                            .disabled(!reads)
                            .loading(self.adding.is_some())
                            .on_click(add),
                    ),
            )
    }
}

impl Import {
    /// Where to drop the file, with a button to choose it instead.
    fn drop_zone(&self, cx: &mut Context<'_, Self>) -> AnyElement {
        let theme = cx.theme();
        v_flex()
            .items_center()
            .gap(space::SIBLING)
            .py_5()
            .rounded(theme.radius_lg)
            .border_1()
            .border_dashed()
            .border_color(theme.input)
            .text_sm()
            .text_color(theme.muted_foreground)
            .child(Icon::new(Lucide::FileBraces).large())
            .child("Drop a theme file here")
            .child(
                Button::new("choose-theme-file")
                    .outline()
                    .with_size(TOOL)
                    .label("Choose file…")
                    .disabled(self.adding.is_some())
                    .on_click(cx.listener(|_, _, _, cx| Self::choose(cx))),
            )
            .into_any_element()
    }

    /// The file's theme in a small preview, or why it doesn't read; with a
    /// button to let go of it.
    fn picked(&self, file: &CustomText, cx: &mut Context<'_, Self>) -> AnyElement {
        let clear = cx.listener(|this, _, _, cx| this.clear(cx));
        let theme = cx.theme();
        match &self.check {
            Check::Reads { first, more } => h_flex()
                .items_start()
                .gap(space::SIBLING)
                .p_2()
                .rounded(theme.radius_lg)
                .bg(theme.secondary)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(preview(first, *more, &file.name, cx)),
                )
                .child(
                    Button::new("clear-theme-file")
                        .custom(ghost_on_secondary(cx))
                        .with_size(TOOL)
                        .icon(gpui_kit::component::IconName::Close)
                        .accessibility_label("Choose another")
                        .tooltip("Choose another")
                        .disabled(self.adding.is_some())
                        .on_click(clear),
                )
                .into_any_element(),
            Check::Fails(why) => v_flex()
                .items_start()
                .gap(space::SIBLING)
                .child(
                    div()
                        .id("theme-file-problem-notice")
                        .test_support()
                        .w_full()
                        .child(
                            Alert::error("theme-file-problem", why.to_string())
                                .title(format!("{} didn't read", file.name))
                                .small(),
                        ),
                )
                .child(
                    Button::new("clear-theme-file")
                        .outline()
                        .with_size(TOOL)
                        .label("Choose another or paste JSON")
                        .disabled(self.adding.is_some())
                        .on_click(clear),
                )
                .into_any_element(),
            Check::Empty => div().into_any_element(),
        }
    }

    /// "Paste theme JSON", and when open, the field with what it reads as.
    fn paste_field(&self, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let theme = cx.theme();
        let toggle = Button::new("paste-theme")
            .ghost()
            .with_size(TOOL)
            .icon(if self.pasting {
                Lucide::ChevronDown
            } else {
                Lucide::ChevronRight
            })
            .label("Paste theme JSON")
            .on_click(cx.listener(|this, _, window, cx| this.toggle_paste(window, cx)));
        let status = match &self.check {
            Check::Reads { first, more } => Some(
                h_flex()
                    .gap(space::PART)
                    .child(Icon::new(Lucide::Check).small().text_color(theme.success))
                    .child(described(first, *more))
                    .into_any_element(),
            ),
            Check::Fails(why) => Some(
                div()
                    .text_color(theme.danger)
                    .child(why.to_string())
                    .into_any_element(),
            ),
            Check::Empty => None,
        };
        v_flex()
            .items_start()
            .gap_2()
            .child(toggle)
            .children(self.pasting.then(|| {
                v_flex()
                    .w_full()
                    .gap_2()
                    .child(
                        textarea(&self.paste, OnRestart::Waits(&self.waits))
                            .font_family(theme.mono_font_family.clone())
                            .disabled(self.adding.is_some()),
                    )
                    .children(status.map(|status| {
                        div()
                            .text_sm()
                            .text_color(theme.muted_foreground)
                            .child(status)
                    }))
            }))
    }
}

/// The first theme, drawn small, with its name, mode and file.
fn preview(
    first: &Rc<ThemeConfig>,
    more: usize,
    file: &str,
    cx: &Context<'_, Import>,
) -> impl IntoElement {
    let theme = cx.theme();
    h_flex()
        .gap_3()
        .child(
            div()
                .flex_none()
                .w(rems(PREVIEW_REMS))
                .aspect_ratio(THUMB_ASPECT)
                .child(thumbnail(Look::of(first))),
        )
        .child(
            v_flex()
                .min_w_0()
                .child(div().font_semibold().truncate().child(first.name.clone()))
                .child(
                    div()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child(described(first, more)),
                )
                .child(
                    div()
                        .text_xs()
                        .truncate()
                        .font_family(theme.mono_font_family.clone())
                        .text_color(theme.muted_foreground)
                        .child(file.to_owned()),
                ),
        )
}

/// "Paper, a light theme", and how many more the file holds.
fn described(first: &ThemeConfig, more: usize) -> String {
    let shade = if first.mode.is_dark() {
        "dark"
    } else {
        "light"
    };
    match more {
        0 => format!("{}, a {shade} theme", first.name),
        more => format!("{}, a {shade} theme, and {more} more", first.name),
    }
}
