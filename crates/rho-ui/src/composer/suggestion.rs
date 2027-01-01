//! The session's suggested next message, which the empty box shows, cut to
//! its one row, in place of its hint. Tab puts it in the box, as does the
//! key drawn after its last letter. Until then it is no part of the message:
//! it isn't sent, nor kept as unsent.

use std::rc::Rc;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonCustomVariant, ButtonRounded, ButtonVariants as _},
    h_flex,
    hover_card::HoverCard,
    input::IndentInline,
    kbd::Kbd,
    scroll::ScrollableElement as _,
    v_flex, ActiveTheme as _, ElementExt as _, Icon, Sizable as _, Size,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, rems, Anchor, App, Bounds, Context, Entity, InteractiveElement as _, IntoElement,
    KeyUpEvent, MouseButton, ParentElement as _, Pixels, Rems, SharedString,
    StatefulInteractiveElement as _, StyleRefinement, Styled as _, TruncateFrom, Window,
};

use super::{Composer, ComposerMode, ComposerState};
use crate::{
    design::{pill, space, text_width, FINGER},
    keys::{by_touch, raises_keyboard},
};

/// The size of a text box's text in Kit (its `input_text_size`).
const TEXT: Rems = Rems(0.875);

/// 28 px: a key as wide as Tab's looks beside its height, a [`pill`]'s.
const KEY_WIDTH: Rems = Rems(1.75);

/// What the empty box shows, and the Tab that took a suggestion.
#[derive(Default)]
pub(super) struct Shown {
    /// What the box shows without a suggestion.
    hint: SharedString,
    /// The space a suggestion has before its key, as last drawn.
    room: Option<Bounds<Pixels>>,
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
            |(text, room)| cut(text, room.size.width, window),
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

    fn drew_room(&mut self, room: Bounds<Pixels>, cx: &mut Context<'_, Self>) {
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
    let size = TEXT.to_pixels(window.rem_size());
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

    /// The key that takes `suggestion`, right after what the box shows of
    /// it: Tab's, or for fingers a pill with an arrow. It lies over the row,
    /// so the box keeps its height, and only the key takes a click from it.
    pub(super) fn render_take(
        &self,
        suggestion: SharedString,
        window: &Window,
        cx: &App,
    ) -> impl IntoElement {
        let state = self.state.read(cx);
        let shown = state.input.read(cx).presentation().placeholder().clone();
        // Until the room is known the box still shows its hint.
        let clipped = state.shown.room.is_some() && shown != suggestion && !by_touch(cx);
        let hint = (!clipped).then_some("Use suggestion (Tab)");
        let key = state
            .shown
            .room
            .map(|_| self.render_key(suggestion.clone(), hint, cx));
        let measured = self.state.downgrade();
        let edge = Size::Medium.input_px();
        let shown_width = text_width(&shown, TEXT, window);
        let row = h_flex()
            .px(edge)
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left(edge)
                    .right(edge)
                    .pr(space::SIBLING + KEY_WIDTH)
                    .child(div().w_full().on_prepaint(move |bounds, _, cx| {
                        let _ = measured.update(cx, |state, cx| state.drew_room(bounds, cx));
                    })),
            )
            .child(div().min_w_0().w(shown_width))
            .children(key.map(|key| div().flex_shrink_0().ml(space::SIBLING).child(key)));
        let Some((room, composer)) = state.shown.room.zip(state.bounds).filter(|_| clipped) else {
            return row.absolute().inset_0().into_any_element();
        };
        let inset = room.left() - composer.left();
        let key_end = room.left()
            + shown_width.min(room.size.width)
            + (space::SIBLING + KEY_WIDTH).to_pixels(window.rem_size());
        let gap = rems(0.375).to_pixels(window.rem_size());
        let above = room.top() - composer.top() + gap;
        // The same gap at the top, and the card's padding on both sides.
        let height = composer.top() - (gap + space::SIBLING.to_pixels(window.rem_size())) * 2.;
        gpui_kit::container_query(move |size, _, _| {
            HoverCard::new("suggestion-row")
                .anchor(Anchor::BottomLeft)
                .trigger_style(StyleRefinement::default().size_full())
                .trigger(row.w(size.width).h(size.height))
                .w(composer.size.width)
                .ml(edge - inset)
                .bottom(above)
                .pl(inset)
                .pr(composer.right() - key_end)
                .py_2()
                .content(move |_, _, cx| {
                    h_flex()
                        .id("suggestion-preview")
                        .test_support()
                        .aria_label(suggestion.clone())
                        .gap(space::SIBLING)
                        .text_sm()
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .max_h(height.max(Pixels::ZERO))
                                .child(
                                    div()
                                        .id("suggestion-words")
                                        .test_support()
                                        .flex_shrink_0()
                                        .child(suggestion.clone()),
                                )
                                .overflow_y_scrollbar(),
                        )
                        .child(
                            h_flex()
                                .w(KEY_WIDTH)
                                .justify_center()
                                .flex_shrink_0()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(Kbd::label("Tab").appearance(false)),
                        )
                })
        })
        .absolute()
        .inset_0()
        .into_any_element()
    }

    /// Kit's `Kbd` draws a key too, but only with text on it, which has no
    /// Tab icon, and takes no click.
    fn render_key(
        &self,
        suggestion: SharedString,
        hint: Option<&'static str>,
        cx: &App,
    ) -> impl IntoElement {
        let state = self.state.clone();
        let label = format!("Use suggestion: {suggestion}");
        let take = Rc::new(move |window: &mut Window, cx: &mut App| {
            state.update(cx, |state, cx| {
                if state.accept(suggestion.clone(), window, cx) && !raises_keyboard(window, cx) {
                    state.focus_end(window, cx);
                }
            });
        });
        let theme = cx.theme();
        let transparent = theme.transparent;
        let button = Button::new("composer-suggestion")
            .custom(
                // The color is the border's; Kit fills with a tint of it.
                ButtonCustomVariant::new(cx)
                    .color(theme.foreground.alpha(0.15))
                    .foreground(theme.muted_foreground)
                    .hover_foreground(theme.foreground),
            )
            .bg(transparent)
            .border_1()
            .h(pill::HEIGHT)
            .w(KEY_WIDTH)
            .accessibility_label(label)
            // Tab goes from the box to the next control, as without it.
            .tab_stop(false)
            .on_click({
                let take = Rc::clone(&take);
                move |_, window, cx| take(window, cx)
            });
        if !by_touch(cx) {
            return button
                .xsmall()
                .icon(Icon::new(Lucide::ArrowRightToLine))
                .rounded(ButtonRounded::Small)
                .border_b_2()
                .when_some(hint, Button::tooltip)
                .into_any_element();
        }
        h_flex()
            .relative()
            .justify_center()
            .h(pill::HEIGHT)
            .w(KEY_WIDTH)
            .child(
                h_flex()
                    .id("composer-suggestion-reach")
                    .test_support()
                    .absolute()
                    .size_full()
                    .min_h(FINGER)
                    .min_w(FINGER)
                    .justify_center()
                    .occlude()
                    // As the button's own: a press leaves the focus alone.
                    .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                    .on_click(move |_, window, cx| take(window, cx))
                    .child(
                        button
                            .small()
                            .icon(Icon::new(Lucide::ArrowRight))
                            .rounded_full(),
                    ),
            )
            .into_any_element()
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
