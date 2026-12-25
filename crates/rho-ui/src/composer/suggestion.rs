//! The session's suggested next message, which the empty box shows, cut to
//! its one row, in place of its hint. Tab puts it in the box, as does the
//! button at the end of the row. Until then it is no part of the message: it
//! isn't sent, nor kept as unsent.

use std::rc::Rc;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    input::IndentInline,
    ActiveTheme as _, ElementExt as _, Sizable as _, Size,
};
use gpui_kit::{
    div, px, rems, App, Context, Entity, InteractiveElement as _, IntoElement, KeyUpEvent,
    MouseButton, ParentElement as _, Pixels, SharedString, StatefulInteractiveElement as _,
    Styled as _, TruncateFrom, Window,
};

use super::{Composer, ComposerMode, ComposerState};
use crate::{
    design::{ghost_on_secondary, space, TOOL},
    keys::{by_touch, raises_keyboard},
};

/// The side of what a finger hits without hitting its neighbour.
#[expect(
    clippy::disallowed_methods,
    reason = "a finger's width doesn't follow the UI scale"
)]
const FINGER: Pixels = px(44.);

/// What the empty box shows, and the Tab that took a suggestion.
#[derive(Default)]
pub(super) struct Shown {
    /// What the box shows without a suggestion.
    hint: SharedString,
    /// The width a suggestion has beside its button, as last drawn.
    room: Option<Pixels>,
    /// The Tab that took a suggestion is still down, so its repeats don't
    /// move the focus on through the page.
    tab_down: bool,
}

impl Shown {
    pub(super) fn new(hint: &'static str) -> Self {
        Self {
            hint: hint.into(),
            ..Self::default()
        }
    }
}

impl ComposerState {
    /// Has the empty box say `hint` while it shows no suggestion.
    pub(crate) fn set_hint(
        &mut self,
        hint: SharedString,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if self.shown.hint == hint {
            return;
        }
        self.shown.hint = hint.clone();
        self.input
            .update(cx, |input, cx| input.set_placeholder(hint, window, cx));
    }

    pub(super) fn tab_released(&mut self) {
        self.shown.tab_down = false;
    }

    /// Words the empty box: with `suggestion`, or its hint.
    pub(super) fn word(
        &self,
        suggestion: Option<&SharedString>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let words = suggestion.zip(self.shown.room).map_or_else(
            || self.shown.hint.clone(),
            |(text, room)| cut(text, room, window),
        );
        if *self.input.read(cx).presentation().placeholder() != words {
            self.input
                .update(cx, |input, cx| input.set_placeholder(words, window, cx));
        }
    }

    /// Puts `suggestion` in the box, as one undo step, with the cursor after
    /// it and the completion menu shut. Says whether the box was empty for
    /// it.
    fn accept(
        &mut self,
        suggestion: SharedString,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> bool {
        if !self.is_empty(cx) {
            return false;
        }
        let end = suggestion.len();
        self.input
            .update(cx, |input, cx| input.replace(suggestion, window, cx));
        self.select(end..end, cx);
        cx.notify();
        true
    }

    /// Takes the text box's Tab for `suggestion`, or as a repeat of the one
    /// that took it; says whether it did.
    fn suggestion_tab(
        &mut self,
        suggestion: Option<SharedString>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> bool {
        if !self.shown.tab_down {
            self.shown.tab_down = suggestion.is_some_and(|text| self.accept(text, window, cx));
        }
        self.shown.tab_down
    }

    fn drew_room(&mut self, room: Pixels, cx: &mut Context<'_, Self>) {
        if self.shown.room.replace(room) != Some(room) {
            // A notify while the window is drawn schedules no frame.
            let this = cx.entity_id();
            cx.defer(move |cx| cx.notify(this));
        }
    }
}

/// `text` cut to `room` with "…": Kit's text box cuts its placeholder
/// without one.
fn cut(text: &SharedString, room: Pixels, window: &Window) -> SharedString {
    // The size of a text box's text in Kit (its `input_text_size`).
    let size = rems(0.875).to_pixels(window.rem_size());
    let font = window.text_style().font();
    let mut line = window.text_system().line_wrapper(font, size);
    line.truncate_line(text.clone(), room, "…", &[], TruncateFrom::End)
        .0
}

impl Composer {
    /// The session's suggested next message, shown while the box is empty
    /// and Send would send it.
    pub(crate) fn suggestion(mut self, suggestion: Option<SharedString>) -> Self {
        self.suggestion = suggestion;
        self
    }

    /// The suggestion, while the box shows it.
    pub(super) fn shown_suggestion(&self, cx: &App) -> Option<SharedString> {
        self.suggestion
            .clone()
            .filter(|_| self.mode == ComposerMode::Send && self.state.read(cx).is_empty(cx))
    }

    /// The end of the row that shows `suggestion`: the key that takes it, or
    /// for fingers, Use. It lies over the row, so the box keeps its height
    /// and the text its width.
    pub(super) fn render_take(&self, suggestion: SharedString, cx: &App) -> impl IntoElement {
        let measured = self.state.downgrade();
        let state = self.state.clone();
        let label = format!("Use suggestion: {suggestion}");
        let take = Rc::new(move |window: &mut Window, cx: &mut App| {
            state.update(cx, |state, cx| {
                if state.accept(suggestion.clone(), window, cx) && !raises_keyboard(window, cx) {
                    state.focus_end(window, cx);
                }
            });
        });
        let touch = by_touch(cx);
        let foreground = cx.theme().foreground;
        let button = Button::new("composer-suggestion")
            .custom(
                // Kit draws a fifth of the color at rest.
                ghost_on_secondary(cx)
                    .color(foreground.alpha(0.6))
                    .hover(foreground.alpha(0.18))
                    .active(foreground.alpha(0.22)),
            )
            .with_size(TOOL)
            .label(if touch { "Use" } else { "Tab" })
            .accessibility_label(label)
            // Tab goes from the box to the next control, as without it.
            .tab_stop(false)
            .on_click({
                let take = Rc::clone(&take);
                move |_, window, cx| take(window, cx)
            });
        h_flex()
            .absolute()
            .inset_0()
            .gap(space::SIBLING)
            .pl(Size::Medium.input_px())
            .child(div().flex_1().on_prepaint(move |bounds, _, cx| {
                let _ = measured.update(cx, |state, cx| state.drew_room(bounds.size.width, cx));
            }))
            .child(if touch {
                h_flex()
                    .id("composer-suggestion-reach")
                    .test_support()
                    .h(FINGER)
                    .min_w(FINGER)
                    .justify_end()
                    .occlude()
                    // As the button's own: a press leaves the focus alone.
                    .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                    .on_click(move |_, window, cx| take(window, cx))
                    .child(button)
                    .into_any_element()
            } else {
                button.into_any_element()
            })
    }
}

/// Offers the text box's Tab to `suggestion`.
pub(super) fn on_tab(
    state: &Entity<ComposerState>,
    suggestion: Option<SharedString>,
) -> impl Fn(&IndentInline, &mut Window, &mut App) + 'static {
    let state = state.clone();
    move |_, window, cx| {
        let suggestion = suggestion.clone();
        if state.update(cx, |state, cx| state.suggestion_tab(suggestion, window, cx)) {
            cx.stop_propagation();
        }
    }
}

pub(super) fn on_key_up(
    state: &Entity<ComposerState>,
) -> impl Fn(&KeyUpEvent, &mut Window, &mut App) + 'static {
    let state = state.clone();
    move |event, _, cx| {
        if event.keystroke.key == "tab" {
            state.update(cx, |state, _| state.tab_released());
        }
    }
}
