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

/// How many warnings a row has room for. Without any, it shows its first
/// line alone.
const WARNINGS: usize = 2;

/// The dialog's width: 576 px at 100%. Beside the plugin dialog's labels,
/// a line of small text holds about 65 characters (the `plugins-long-all`
/// shot), within the 75 a line of prose reads well at.
const DIALOG_REMS: f32 = 36.;

/// A row's controls at its end, drawn as Kit draws a field.
type Controls = Rc<dyn Fn(&RenderOptions, &mut Window, &mut App) -> AnyElement>;

/// What Show all opens in place of the row's lines, under its warnings.
pub(super) type Facts = Rc<dyn Fn(&mut Window, &mut App) -> AnyElement>;

/// A row titled `title`, with its warnings under the title, or else the first
/// of its other lines, and its controls at its end. The dialog shows every
/// line, warnings first.
pub(super) struct DetailedRow {
    id: SharedString,
    title: SharedString,
    warnings: Vec<SharedString>,
    wraps_warnings: bool,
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
            wraps_warnings: false,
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

    /// Wraps the warnings instead of cutting them, for ones that must be read
    /// whole, and shows the last however many come before it.
    pub(super) fn wrap_warnings(mut self) -> Self {
        self.wraps_warnings = true;
        self
    }

    /// Lets search find the row by `keyword` too, besides its title and
    /// its lines.
    pub(super) fn keyword(mut self, keyword: impl Into<SharedString>) -> Self {
        self.keywords.push(keyword.into());
        self
    }

    /// Every line, as the dialog shows them.
    fn all(&self) -> impl Iterator<Item = &SharedString> {
        self.warnings.iter().chain(&self.lines)
    }

    /// The lines the row shows, by their place in [`Self::all`].
    fn shown(&self) -> impl Iterator<Item = (usize, &SharedString)> {
        let last = self.warnings.len().saturating_sub(1);
        let crowded = self.wraps_warnings && last >= WARNINGS;
        let room = self.warnings.len().clamp(1, WARNINGS);
        self.all().enumerate().filter(move |(ix, _)| {
            if crowded {
                *ix < WARNINGS - 1 || *ix == last
            } else {
                *ix < room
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
            .when(self.wraps_warnings, |lines| lines.gap(space::PART))
            .text_sm()
            .text_color(cx.theme().muted_foreground)
            .children(self.shown().enumerate().map(|(place, (ix, line))| {
                let wraps = self.wraps_warnings && ix < self.warnings.len();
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
        crate::confirm::open_dialog(window, cx, move |dialog, window, cx| {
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
            dialog
                .entrance(DialogEntrance::Fade)
                .w(window.rem_size() * DIALOG_REMS)
                .title(row.title.clone())
                .child(
                    v_flex()
                        .gap(space::SIBLING)
                        .text_sm()
                        .children(warnings)
                        .children(rest),
                )
        });
    }
}
