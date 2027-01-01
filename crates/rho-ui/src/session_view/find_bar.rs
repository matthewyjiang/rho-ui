//! The find bar: Cmd/Ctrl+F's field over the transcript, saying which match
//! is current of how many, with buttons to move between them. Docked above
//! the transcript rather than floating over it, so it hides no match. Its
//! look follows Kit's editor search panel.
//!
//! The transcript does the finding ([`crate::transcript::find`]); the bar
//! tells the session view what the user typed and pressed.

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Escape, Input, InputEvent, InputState},
    ActiveTheme as _, Disableable as _, Icon, IconName, Sizable as _,
};
use gpui_kit::{
    div, rems, App, AppContext as _, Context, Entity, Focusable as _, InteractiveElement as _,
    IntoElement, ParentElement as _, Rems, SharedString, StatefulInteractiveElement as _,
    Styled as _, Subscription, Window,
};

use super::older::Progress;
use super::SessionView;
use crate::design::{space, IconLine, OnIconLine as _, CONTENT_WIDTH, FIELD, TOOL};
use crate::transcript::find::{Count, Direction, Found};

/// The field keeps this much in a narrow pane, such as a side chat: its
/// icon and some ten letters.
const LEAST_FIELD: Rems = Rems(8.);

/// The find bar of a session view, while open.
pub(super) struct FindBar {
    input: Entity<InputState>,
    _events: Subscription,
}

impl FindBar {
    /// A bar whose field reports to the session view: each edit finds
    /// again, Enter moves to the next match and Shift+Enter the previous.
    pub(super) fn new(window: &mut Window, cx: &mut Context<'_, SessionView>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Find in transcript"));
        let events =
            cx.subscribe_in(
                &input,
                window,
                |this, _, event: &InputEvent, window, cx| match event {
                    InputEvent::Change => this.find_query(window, cx),
                    InputEvent::PressEnter { shift: false, .. } => {
                        this.find_step(Direction::Next, window, cx);
                    }
                    InputEvent::PressEnter { shift: true, .. } => {
                        this.find_step(Direction::Previous, window, cx);
                    }
                    InputEvent::Focus | InputEvent::Blur => {}
                },
            );
        Self {
            input,
            _events: events,
        }
    }

    pub(super) fn query(&self, cx: &Context<'_, SessionView>) -> SharedString {
        self.input.read(cx).value()
    }

    /// Puts `query` in the field, without finding it: the session view
    /// finds it where it wants the current match.
    pub(super) fn set_query(
        &self,
        query: &str,
        window: &mut Window,
        cx: &mut Context<'_, SessionView>,
    ) {
        self.input.update(cx, |input, cx| {
            input.set_value(query.to_owned(), window, cx);
        });
    }

    /// Puts the keyboard in the field, its text selected to type over.
    pub(super) fn focus(&self, window: &mut Window, cx: &mut Context<'_, SessionView>) {
        self.input.update(cx, |input, cx| {
            input.focus(window, cx);
            input.select_all(window, cx);
        });
    }

    pub(super) fn is_focused(&self, window: &Window, cx: &App) -> bool {
        self.input.focus_handle(cx).is_focused(window)
    }

    /// The bar, given what the transcript found, and how far back it
    /// searched while it pages in older history, `progress`.
    pub(super) fn render(
        &self,
        found: Found,
        progress: Option<Progress>,
        window: &Window,
        cx: &mut Context<'_, SessionView>,
    ) -> impl IntoElement {
        let theme = cx.theme();
        let line = IconLine::of(rems(0.75), window, cx);
        let Found { count, skipped } = found;
        let label: SharedString = match count {
            Count::NoQuery => SharedString::default(),
            // No miss is said before the search reaches the beginning.
            Count::NoMatches if progress.is_some() => SharedString::default(),
            Count::NoMatches => "No results".into(),
            Count::At { current, total } => format!("{current} of {total}").into(),
        };
        let label = if skipped && !label.is_empty() {
            format!("{label} · hidden output not searched").into()
        } else {
            label
        };
        let none = !matches!(count, Count::At { .. });
        let step = |id: &'static str, icon, tooltip: &'static str, direction| {
            Button::new(id)
                .with_size(FIELD)
                .ghost()
                .icon(icon)
                .accessibility_label(tooltip)
                .tooltip(tooltip)
                .disabled(none)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.find_step(direction, window, cx);
                }))
        };
        let previous = step(
            "find-previous",
            IconName::ChevronUp,
            "Previous match",
            Direction::Previous,
        );
        let next = step(
            "find-next",
            IconName::ChevronDown,
            "Next match",
            Direction::Next,
        );
        div()
            .id("find-bar")
            .test_support()
            // The field lets Escape go up to here, which closes what a match
            // opened, then the bar, rather than stopping the turn.
            .on_action(cx.listener(|this, _: &Escape, window, cx| {
                if !this.close_messages(window, cx) {
                    this.close_find(window, cx);
                }
            }))
            .w_full()
            .px_4()
            .py_2()
            .border_b_1()
            .border_color(theme.border)
            .child(
                // At the transcript's measure, over its text.
                h_flex()
                    .w_full()
                    .max_w(CONTENT_WIDTH)
                    .mx_auto()
                    .gap(space::SIBLING)
                    // The buttons go under the field where both don't fit.
                    .flex_wrap()
                    .justify_end()
                    .child(
                        // The steps and close take its size, so they stand
                        // as tall as it.
                        Input::new(&self.input)
                            .id("find-field")
                            .with_size(FIELD)
                            .prefix(Icon::new(IconName::Search).text_color(theme.muted_foreground))
                            .flex_1()
                            .min_w(LEAST_FIELD),
                    )
                    .child(
                        div()
                            .id("find-count")
                            .aria_label(label.clone())
                            .test_support()
                            // Beside the field at its least, a note wraps.
                            .min_w_16()
                            .text_color(theme.muted_foreground)
                            .on_icon_line(line)
                            .child(label),
                    )
                    // One cluster of icon buttons.
                    .child(
                        h_flex()
                            .flex_shrink_0()
                            .gap(space::PART)
                            .child(previous)
                            .child(next)
                            .child(
                                Button::new("find-close")
                                    .with_size(FIELD)
                                    .ghost()
                                    .icon(IconName::Close)
                                    .accessibility_label("Close")
                                    .tooltip("Close")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.close_find(window, cx);
                                    })),
                            ),
                    ),
            )
            .children(progress.map(|progress| progress_line(progress, cx)))
    }
}

/// Find's line under the field while it pages in older history.
fn progress_line(progress: Progress, cx: &mut Context<'_, SessionView>) -> impl IntoElement {
    let theme = cx.theme();
    let muted = theme.muted_foreground;
    let warning = theme.warning;
    let line = h_flex()
        .id("find-progress")
        .test_support()
        .w_full()
        .max_w(CONTENT_WIDTH)
        .mx_auto()
        .pt_1()
        .gap_1p5()
        .text_xs()
        .text_color(muted);
    match progress {
        Progress::Searching(text) => line.child(text),
        Progress::Failed(text) => line
            .child(
                Icon::new(IconName::TriangleAlert)
                    .xsmall()
                    .text_color(warning),
            )
            .child(text)
            .child(
                Button::new("find-retry")
                    .label("Retry")
                    .with_size(TOOL)
                    .outline()
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.retry_older(window, cx);
                    })),
            ),
    }
}
