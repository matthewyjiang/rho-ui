//! React opens a short row. Only the full picker needs an input and a list.
//! Kit has no emoji grid: virtualize its rows so we only draw visible glyphs.

use std::rc::Rc;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Enter, Escape, Input, InputEvent, InputState, MoveDown, MoveLeft, MoveRight, MoveUp},
    popover::{Popover, PopoverState},
    v_flex, ActiveTheme as _, Icon, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, img, rems, uniform_list, Anchor, AnyElement, App, AppContext as _, Bounds, Context,
    ElementId, Entity, FocusHandle, Focusable as _, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, ScrollStrategy, SharedString, Styled as _, Subscription,
    UniformListScrollHandle, Window,
};

use crate::{design::touch_size, emoji, menus::fit_popover, window_fit::popup_room};

use rho_ui_core::chat::QUICK;

struct Picker {
    trigger: Bounds<Pixels>,
    bar_focus: FocusHandle,
    cursor: Option<usize>,
    search: Option<Search>,
    images: emoji::ReactionImages,
}

struct Search {
    input: Entity<InputState>,
    _changes: Subscription,
    results: Rc<[&'static str]>,
    scroll: UniformListScrollHandle,
}

fn matches(query: &str) -> Rc<[&'static str]> {
    let query = query.trim().to_lowercase();
    emojis::iter()
        .filter(|emoji| emoji.unicode_version() <= emojis::UnicodeVersion::new(14, 0))
        .filter(|emoji| {
            query.is_empty()
                || emoji.as_str() == query
                || emoji.name().to_lowercase().contains(&query)
                || emoji.shortcodes().any(|name| name.contains(&query))
        })
        .map(emojis::Emoji::as_str)
        .collect()
}

impl Picker {
    fn expand(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Search"));
        let changes = cx.subscribe(&input, |this, input, event, cx| {
            if let (InputEvent::Change, Some(search)) = (event, &mut this.search) {
                search.results = matches(&input.read(cx).value());
                search.scroll.scroll_to_item(0, ScrollStrategy::Top);
                this.cursor = Some(0);
                cx.notify();
            }
        });
        input.focus_handle(cx).focus(window, cx);
        self.cursor = None;
        self.search = Some(Search {
            input,
            _changes: changes,
            results: matches(""),
            scroll: UniformListScrollHandle::new(),
        });
        cx.notify();
    }
}

/// Use a stable id per message. Picking the current emoji reports it again:
/// the same send path handles both replacement and removal.
pub(super) fn picker(
    id: impl Into<ElementId>,
    trigger: Button,
    current: Option<&str>,
    window: &mut Window,
    cx: &mut App,
    pick: impl Fn(&str, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let id = id.into();
    let state = window.use_keyed_state(id.clone(), cx, |_, cx| Picker {
        trigger: Bounds::default(),
        bar_focus: cx.focus_handle(),
        cursor: None,
        search: None,
        images: emoji::ReactionImages::default(),
    });
    let current = current.map(SharedString::from);
    let pick: Rc<Pick> = Rc::new(pick);
    let measured = state.clone();
    let reset = state.clone();
    let picker = state.read(cx);
    let side = touch_size(rems(2.25), window);
    let room = popup_room(window);
    // Kit's p_1 on both edges and its default gap from the trigger.
    let padding = window.rem_size() * 0.5;
    let gap = window.rem_size() * 0.25;
    let width = room.width - padding;
    let extra = current
        .as_deref()
        .filter(|s| picker.search.is_none() && !QUICK.contains(s));
    let count = QUICK.len() + 1 + extra.map_or(0, |s| 1 + usize::from(emojis::get(s).is_none()));
    let columns = (1..=count).rev().find(|&n| side * n <= width).unwrap_or(1);
    // Four rows under Kit's small input (h_6) and gap_2, as in the design.
    let header = window.rem_size() * 2.;
    let grid_height = (side * 4.).min((room.height - padding - header).max(side));
    let height = if picker.search.is_some() {
        header + grid_height
    } else {
        side * count.div_ceil(columns)
    };
    let below = window.viewport_size().height - picker.trigger.bottom();
    let anchor = if below < height + padding + gap && picker.trigger.top() > below {
        Anchor::BottomLeft
    } else {
        Anchor::TopLeft
    };
    let popover = fit_popover(Popover::new("emoji-picker"), window)
        .anchor(anchor)
        .p_1()
        .rounded_xl()
        .track_focus(&picker.bar_focus)
        .trigger(trigger)
        .on_open_change(move |open, _, cx| {
            if !open {
                reset.update(cx, |picker, cx| {
                    picker.search = None;
                    picker.images = emoji::ReactionImages::default();
                    picker.cursor = None;
                    cx.notify();
                });
            }
        })
        .content(move |_, window, cx| {
            let panel = Rc::new(Panel {
                state: state.clone(),
                popover: cx.entity(),
                pick: Rc::clone(&pick),
                current: current.clone(),
                side,
                columns,
            });
            if let Some(search) = &state.read(cx).search {
                panel.grid(search, grid_height, cx).into_any_element()
            } else {
                panel.bar(window, cx).into_any_element()
            }
        });
    div()
        .on_children_prepainted(move |bounds, _, cx| {
            if let Some(&trigger) = bounds.first() {
                measured.update(cx, |picker, _| picker.trigger = trigger);
            }
        })
        .id(id)
        .child(popover)
}

type Pick = dyn Fn(&str, &mut Window, &mut App);

/// Shared by the choices of one open popover, including its keyboard handlers.
struct Panel {
    state: Entity<Picker>,
    popover: Entity<PopoverState>,
    pick: Rc<Pick>,
    current: Option<SharedString>,
    side: Pixels,
    columns: usize,
}

impl Panel {
    fn dismiss(&self, window: &mut Window, cx: &mut App) {
        self.popover
            .update(cx, |popover, cx| popover.dismiss(window, cx));
    }

    fn choose(&self, emoji: Option<&str>, window: &mut Window, cx: &mut App) {
        if let Some(emoji) = emoji {
            self.dismiss(window, cx);
            (self.pick)(emoji, window, cx);
        } else {
            self.state
                .update(cx, |picker, cx| picker.expand(window, cx));
        }
    }

    fn step(&self, delta: isize, len: usize, cx: &mut App) {
        cx.stop_propagation();
        if len == 0 {
            return;
        }
        self.state.update(cx, |picker, cx| {
            let next = match picker.cursor {
                Some(ix) => ix.saturating_add_signed(delta).min(len - 1),
                None if delta < 0 => len - 1,
                None => 0,
            };
            picker.cursor = Some(next);
            if let Some(search) = &picker.search {
                search
                    .scroll
                    .scroll_to_item(next / self.columns, ScrollStrategy::Nearest);
            }
            cx.notify();
        });
    }

    fn button(
        self: &Rc<Self>,
        ix: usize,
        emoji: Option<SharedString>,
        window: &Window,
        cx: &App,
    ) -> Button {
        let panel = Rc::clone(self);
        let glyph = emoji.as_deref().and_then(emojis::get);
        let label = glyph
            .map(emojis::Emoji::name)
            .or(emoji.as_deref())
            .unwrap_or("More emoji");
        let selected = emoji.is_some() && emoji == self.current;
        let button = Button::new(emoji.clone().unwrap_or_else(|| "more-emoji".into()))
            .ghost()
            .tab_stop(false)
            .accessibility_label(label.to_owned())
            .size(self.side)
            .p_0()
            .rounded(self.side / 2.)
            .when(selected, |b| b.bg(cx.theme().accent))
            .when(self.state.read(cx).cursor == Some(ix), |b| {
                b.border_1().border_color(cx.theme().ring)
            });
        match (glyph, &emoji) {
            (Some(glyph), _) => button
                .toggled(selected)
                .child(self.glyph(glyph, window, cx)),
            (None, Some(s)) => {
                // A word like “thanks” needs more room than one emoji.
                let width = self.side * self.columns.min(2);
                button
                    .toggled(selected)
                    .w(width)
                    .child(div().max_w(width).truncate().text_xs().child(s.clone()))
            }
            (None, None) => button.icon(
                Icon::new(Lucide::FaceSlightlySmilingPlus).text_color(cx.theme().muted_foreground),
            ),
        }
        .on_click(move |_, window, cx| panel.choose(emoji.as_deref(), window, cx))
    }

    fn bar(self: &Rc<Self>, window: &Window, cx: &App) -> impl IntoElement {
        let choices: Vec<_> = QUICK
            .into_iter()
            .map(SharedString::from)
            .chain(
                self.current
                    .clone()
                    .filter(|s| !QUICK.contains(&s.as_ref())),
            )
            .collect();
        let panel = Rc::clone(self);
        let row = h_flex()
            .flex_wrap()
            .w(self.side * self.columns)
            .track_focus(&self.state.read(cx).bar_focus)
            .children(
                choices
                    .iter()
                    .enumerate()
                    .map(|(i, s)| self.button(i, Some(s.clone()), window, cx)),
            )
            .child(self.button(choices.len(), None, window, cx));
        row.capture_key_down(move |event, window, cx| {
            match event.keystroke.key.as_str() {
                "left" | "up" => panel.step(-1, choices.len() + 1, cx),
                "right" | "down" => panel.step(1, choices.len() + 1, cx),
                "enter" | "space" => {
                    let ix = panel.state.read(cx).cursor.unwrap_or(0);
                    panel.choose(choices.get(ix).map(AsRef::as_ref), window, cx);
                }
                _ => return,
            }
            cx.stop_propagation();
        })
    }

    fn grid(self: &Rc<Self>, search: &Search, height: Pixels, cx: &App) -> impl IntoElement {
        let results = Rc::clone(&search.results);
        let len = results.len();
        let columns = self.columns;
        let panel = Rc::clone(self);
        let list = uniform_list(
            "emoji-results",
            len.div_ceil(columns),
            move |range, window, cx| {
                range
                    .map(|row| {
                        let start = row * columns;
                        h_flex().h(panel.side).children(
                            (start..(start + columns).min(len))
                                .map(|ix| panel.button(ix, Some(results[ix].into()), window, cx)),
                        )
                    })
                    .collect()
            },
        )
        .track_scroll(&search.scroll)
        .h(height);
        let left = Rc::clone(self);
        let right = Rc::clone(self);
        let up = Rc::clone(self);
        let down = Rc::clone(self);
        let enter = Rc::clone(self);
        let escape = Rc::clone(self);
        let results = Rc::clone(&search.results);
        v_flex()
            .w(self.side * columns)
            .gap_2()
            .capture_action(move |_: &MoveLeft, _, cx| left.step(-1, len, cx))
            .capture_action(move |_: &MoveRight, _, cx| right.step(1, len, cx))
            .capture_action(move |_: &MoveUp, _, cx| up.step(-(columns.cast_signed()), len, cx))
            .capture_action(move |_: &MoveDown, _, cx| down.step(columns.cast_signed(), len, cx))
            .capture_action(move |_: &Escape, window, cx| {
                cx.stop_propagation();
                escape.dismiss(window, cx);
            })
            .capture_action(move |_: &Enter, window, cx| {
                cx.stop_propagation();
                let ix = enter.state.read(cx).cursor.unwrap_or(0);
                if let Some(&emoji) = results.get(ix) {
                    enter.choose(Some(emoji), window, cx);
                }
            })
            .child(Input::new(&search.input).small().focus_bordered(false))
            .when_else(
                len == 0,
                |grid| {
                    grid.child(
                        h_flex()
                            .h(height)
                            .justify_center()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child("No emoji found"),
                    )
                },
                |grid| grid.child(list),
            )
    }

    fn glyph(&self, glyph: &'static emojis::Emoji, window: &Window, cx: &App) -> AnyElement {
        let side = window.rem_size() * 1.25;
        match self
            .state
            .read(cx)
            .images
            .image(glyph, side, cx.theme().foreground, window, cx)
        {
            Some(bitmap) => img(bitmap).size(side).into_any_element(),
            None => div()
                .text_size(side)
                .line_height(side)
                .child(glyph.as_str())
                .into_any_element(),
        }
    }
}
