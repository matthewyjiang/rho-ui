//! A Settings row with lines of details under its title, kept a fixed
//! height: each line on one line of its own, cut with an ellipsis where
//! it doesn't fit, and at most [`SHOWN`] of them. When any is cut, the row
//! shows one line fewer and Show all, which opens every line in full, or
//! what the row gives in their place, in a dialog.
//!
//! Laid out as Kit's own row is (`SettingItem::Item`), whose description
//! is text Kit draws whole, however long.

use std::rc::Rc;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    dialog::DialogEntrance,
    h_flex,
    label::Label,
    setting::{RenderOptions, SettingItem},
    v_flex, ActiveTheme as _, AxisExt as _, ElementExt as _, Sizable as _, WindowExt as _,
};
use gpui_kit::{
    div, prelude::FluentBuilder as _, AnyElement, App, Bounds, Entity, InteractiveElement as _,
    IntoElement, ParentElement as _, Pixels, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window,
};

use crate::design::space;

/// The most lines of details a row shows. Four keep each row of the
/// fixtures whole at 100% in the default window: a plugin's version and
/// description, where it came from, what it brings, and one warning
/// (`scratch`). A row with more shows three and Show all, as tall again.
const SHOWN: usize = 4;

/// The dialog's width: 576 px at 100%. Beside the plugin dialog's labels,
/// a line of small text holds about 65 characters (the `plugins-long-all`
/// shot), within the 75 a line of prose reads well at.
const DIALOG_REMS: f32 = 36.;

/// A row's controls at its end, drawn as Kit draws a field.
type Controls = Rc<dyn Fn(&RenderOptions, &mut Window, &mut App) -> AnyElement>;

/// What Show all opens in place of the row's lines, under its warnings.
pub(super) type Facts = Rc<dyn Fn(&mut Window, &mut App) -> AnyElement>;

/// A row titled `title`: its warnings, then its other lines, under the
/// title, and its controls at its end. Warnings come first, so the cap
/// cuts the other lines before them, and the dialog colours them.
pub(super) struct DetailedRow {
    id: SharedString,
    title: SharedString,
    warnings: Vec<SharedString>,
    lines: Vec<SharedString>,
    controls: Controls,
    facts: Option<Facts>,
    keywords: Vec<SharedString>,
}

/// `lines` one to a line: a line holding a newline would take two in the
/// row, and a blank one a line for nothing.
fn split(lines: impl IntoIterator<Item = String>) -> Vec<SharedString> {
    lines
        .into_iter()
        .flat_map(|line| {
            line.lines()
                .filter(|line| !line.trim().is_empty())
                .map(|line| SharedString::from(line.to_owned()))
                .collect::<Vec<_>>()
        })
        .collect()
}

impl DetailedRow {
    /// `id` names the row; its Show all is `{id}-all`, and the dialog's
    /// lines past the warnings `{id}-line-{ix}`.
    pub(super) fn new<E: IntoElement>(
        id: impl Into<SharedString>,
        title: impl Into<SharedString>,
        warnings: impl IntoIterator<Item = String>,
        lines: impl IntoIterator<Item = String>,
        controls: impl Fn(&RenderOptions, &mut Window, &mut App) -> E + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            warnings: split(warnings),
            lines: split(lines),
            controls: Rc::new(move |options, window, cx| {
                controls(options, window, cx).into_any_element()
            }),
            facts: None,
            keywords: Vec::new(),
        }
    }

    /// Shows `facts` in the dialog in place of the row's lines.
    pub(super) fn facts(mut self, facts: Facts) -> Self {
        self.facts = Some(facts);
        self
    }

    /// Lets search find the row by `keyword` too, besides its title and
    /// its lines.
    pub(super) fn keyword(mut self, keyword: impl Into<SharedString>) -> Self {
        self.keywords.push(keyword.into());
        self
    }

    /// Every line, as the row shows them.
    fn all(&self) -> impl Iterator<Item = &SharedString> {
        self.warnings.iter().chain(&self.lines)
    }

    pub(super) fn item(self) -> SettingItem {
        let keywords: Vec<SharedString> = std::iter::once(self.title.clone())
            .chain(self.all().cloned())
            .chain(self.keywords.iter().cloned())
            .collect();
        let row = Rc::new(self);
        SettingItem::render(move |options, window, cx| row.render(options, window, cx))
            .keywords(keywords)
    }

    fn render(
        self: &Rc<Self>,
        options: &RenderOptions,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        // Whether a line the row shows whole is too wide for it, as the
        // last frame laid it out.
        let cut = window.use_keyed_state(
            SharedString::from(format!("{}-cut", self.id)),
            cx,
            |_, _| false,
        );
        let count = self.all().count();
        let too_many = count > SHOWN;
        // `cut` may be left over from lines the row no longer has.
        let clipped = too_many || (count > 0 && *cut.read(cx));
        let shown = if clipped { SHOWN - 1 } else { SHOWN };
        let lines = (count > 0).then(|| {
            let details = v_flex()
                .w_full()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .children(self.all().take(shown).enumerate().map(|(ix, line)| {
                    // `{id}-shown-{ix}`, labelled with the whole line, which
                    // it may cut.
                    div()
                        .id(SharedString::from(format!("{}-shown-{ix}", self.id)))
                        .test_support()
                        .aria_label(line.clone())
                        .w_full()
                        .min_w_0()
                        .when(ix < self.warnings.len(), |line| {
                            line.text_color(cx.theme().foreground)
                        })
                        .truncate()
                        .child(line.clone())
                }));
            if too_many {
                details
            } else {
                let (lines, cut) = (self.all().cloned().collect::<Vec<_>>(), cut.clone());
                details.on_prepaint(move |bounds, window, cx| {
                    measure(&lines, &cut, bounds, window, cx);
                })
            }
        });
        let more = clipped.then(|| {
            let row = Rc::clone(self);
            Button::new(SharedString::from(format!("{}-all", self.id)))
                .link()
                .small()
                .label("Show all")
                .accessibility_label(format!("Show all of {}", self.title))
                .on_click(move |_, window, cx| row.open(window, cx))
        });
        let text = v_flex()
            .flex_1()
            .min_w_0()
            .items_start()
            .child(Label::new(self.title.clone()).text_sm())
            .children(lines)
            .children(more);
        let row = if options.layout().is_vertical() {
            v_flex().child(text.w_full())
        } else {
            h_flex().justify_between().child(text.max_w_3_5())
        };
        row.id(self.id.clone())
            .test_support()
            .w_full()
            .gap(space::GROUP)
            .child((self.controls)(options, window, cx))
            .into_any_element()
    }

    /// Opens the dialog: the warnings, then every other line, or the facts
    /// the row gives instead.
    fn open(self: &Rc<Self>, window: &mut Window, cx: &mut App) {
        let row = Rc::clone(self);
        window.open_dialog(cx, move |dialog, window, _| {
            let row = Rc::clone(&row);
            dialog
                .entrance(DialogEntrance::Fade)
                .w(window.rem_size() * DIALOG_REMS)
                .title(row.title.clone())
                .content(move |content, window, cx| {
                    let warning = cx.theme().foreground;
                    let warnings = row.warnings.iter().map(|line| {
                        div()
                            .text_color(warning)
                            .child(line.clone())
                            .into_any_element()
                    });
                    let rest = match &row.facts {
                        Some(facts) => vec![facts(window, cx)],
                        None => row
                            .lines
                            .iter()
                            .enumerate()
                            .map(|(ix, line)| {
                                div()
                                    .id(SharedString::from(format!("{}-line-{ix}", row.id)))
                                    .test_support()
                                    .aria_label(line.clone())
                                    .child(line.clone())
                                    .into_any_element()
                            })
                            .collect(),
                    };
                    content
                        .gap(space::SIBLING)
                        .text_sm()
                        .children(warnings.collect::<Vec<_>>())
                        .children(rest)
                })
        });
    }
}

/// Notes in `cut` whether any of `lines`, in the text style they're drawn
/// in, is wider than `bounds`, where each gets cut. It changes only with
/// the width the row gets, never with what the row shows, so it settles
/// in the next frame.
fn measure(
    lines: &[SharedString],
    cut: &Entity<bool>,
    bounds: Bounds<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    let style = window.text_style();
    let size = style.font_size.to_pixels(window.rem_size());
    let wider = lines.iter().any(|line| {
        let run = style.to_run(line.len());
        let shaped = window
            .text_system()
            .shape_line(line.clone(), size, &[run], None);
        shaped.width > bounds.size.width
    });
    if wider != *cut.read(cx) {
        cut.update(cx, |cut, cx| {
            *cut = wider;
            cx.notify();
        });
    }
}
