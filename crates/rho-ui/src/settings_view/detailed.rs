//! Compact extension summaries. The full record always opens from the name,
//! including when the summary fits or search matches a hidden line.

use std::rc::Rc;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    dialog::DialogEntrance,
    h_flex,
    setting::{RenderOptions, SettingItem},
    v_flex, ActiveTheme as _, AxisExt as _,
};
use gpui_kit::{
    div, prelude::FluentBuilder as _, AnyElement, App, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window,
};

use crate::design::space;

/// Room for a description and its source, or a warning and context.
const SHOWN: usize = 2;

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
/// cuts the other lines before them, and the dialog shows them first.
pub(super) struct DetailedRow {
    id: SharedString,
    title: SharedString,
    warnings: Vec<SharedString>,
    wraps_last_warning: bool,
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
            wraps_last_warning: false,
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

    /// Wraps the last warning instead of cutting it, and shows it however
    /// many come before it, for one that must be read whole.
    pub(super) fn wrap_last_warning(mut self) -> Self {
        self.wraps_last_warning = true;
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

    /// The lines the row has room for, by their place in [`Self::all`].
    fn shown(&self) -> impl Iterator<Item = (usize, &SharedString)> {
        let last = self.warnings.len().saturating_sub(1);
        let crowded = self.wraps_last_warning && last >= SHOWN;
        self.all().enumerate().filter(move |(ix, _)| {
            if crowded {
                *ix < SHOWN - 1 || *ix == last
            } else {
                *ix < SHOWN
            }
        })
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
        let lines = v_flex()
            .w_full()
            .text_sm()
            .text_color(cx.theme().muted_foreground)
            .children(self.shown().enumerate().map(|(place, (ix, line))| {
                let wraps = self.wraps_last_warning && ix + 1 == self.warnings.len();
                div()
                    .id(SharedString::from(format!("{}-shown-{place}", self.id)))
                    .test_support()
                    .aria_label(line.clone())
                    .w_full()
                    .min_w_0()
                    .when(!wraps, gpui_kit::Styled::truncate)
                    .when(ix < self.warnings.len(), |line| {
                        line.text_color(cx.theme().foreground)
                    })
                    .child(line.clone())
            }));
        let name = div()
            .min_w_0()
            .truncate()
            .text_sm()
            .text_color(cx.theme().foreground)
            .font_weight(gpui_kit::FontWeight::MEDIUM)
            .child(self.title.clone());
        // The name opens the full record: an icon beside each would repeat
        // down the page.
        let heading = if self.facts.is_some() || self.all().next().is_some() {
            let row = Rc::clone(self);
            let more = Button::new(SharedString::from(format!("{}-all", self.id)))
                .text()
                .min_w_0()
                .max_w_full()
                .flex_shrink_1()
                .tooltip("Show details")
                .accessibility_label(format!("Show all of {}", self.title))
                .child(name)
                .on_click(move |_, window, cx| row.open(window, cx));
            h_flex().w_full().child(more)
        } else {
            name
        };
        let text = v_flex().flex_1().min_w_0().child(heading).child(lines);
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
        crate::confirm::open_dialog(window, cx, move |dialog, window, _| {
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
