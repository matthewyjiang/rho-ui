//! The settings panel's layout: the switch over the model list that says
//! whose model it picks, the list, and the band under it of what goes with
//! the choice: the session's reasoning and fast mode, or the reasoning
//! level and mode of the sessions it starts ([`started`]); for a runtime
//! that sets its own reasoning, the options of its agent a person chooses
//! ([`runtime_options`]). The list takes the height the window
//! leaves above the panel's button, so both bars always show. Under them,
//! where the model is for less than someone could take it for, the foot
//! says what for ([`Reach`]).

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _, Toggle, ToggleVariants as _},
    h_flex,
    list::{List, ListState},
    v_flex, ActiveTheme as _, Disableable as _, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, rems, Anchor, AnyElement, App, Bounds, ClickEvent, Decorations, Div, Edges, Entity,
    FocusHandle, InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton, MouseUpEvent,
    ParentElement as _, Pixels, Rems, StatefulInteractiveElement, Styled, WeakEntity, Window,
};
use rho_ui_core::{Kind, OptionChange, ReasoningLevel, SessionOptions};

use super::model_list::ModelList;
use super::runtime_options::{self, OptionsView};
use super::started::{self, Applies, Shown};
use super::{
    choice_menu, Availability, Change, MenuChoice, Picking, Place, Reach, SessionSettings,
    SettingsEvent,
};
use crate::design::{space, CHROME, DISABLED_OPACITY, LIST_ROW};
use crate::segmented;
use crate::view_focus::StartWord;
use crate::window_fit::{popup_room, Room as Fits};

/// The width of the settings panel, which the list fills, when the window
/// has room ([`content_width`]): ten rows of model names (Claude Fable 5.2,
/// Kimi K3) with room for a provider id, and reasoning levels side by side
/// beside fast mode, measured as [`segmented::fits`] does. Five, as
/// Claude's largest models offer, fit at every UI scale even in the
/// narrowest window: at 175% they take 525 px of its 613 in `DejaVu Sans`,
/// the widest font measured. Seven fit at 100% in a window with room in
/// Ubuntu (391 px of 396) and Liberation Sans (380), not in `DejaVu Sans`
/// (412), which shows them as a menu.
const PANEL_WIDTH: Rems = Rems(28.);

/// From the foot to the line over it and to the panel's edge, and around
/// the levels above that line.
const FOOT_GAP: Rems = space::SIBLING;

/// The panel's edge to its parts: the list's rows, the search field and
/// the bands, whose hairlines it insets alike.
pub(super) const PANEL_INSET: Rems = space::PART;

/// Search, ten rows, and the divider between Rho and other agents. Without
/// the extra row, the last visible choice drops below the fold.
const LIST_HEIGHT: Rems = Rems(22. + LIST_ROW.0);

/// The list's search field and the line under it.
const SEARCH_HEIGHT: Rems = Rems(2.125);

/// What a setting's list needs under its button, or it opens over it: its
/// search field and six rows.
const FIELD_LEAST: Rems = Rems(SEARCH_HEIGHT.0 + 6. * LIST_ROW.0);

/// The least the model list takes when the window leaves less: its search
/// field and three rows. A window shorter still lets the panel cover its
/// button rather than hide a bar.
const LIST_LEAST: Rems = Rems(8.);

/// The least it takes over the choice of a daemon with live inheritance,
/// whose source and note take two rows more, over the foot, and on a phone's
/// page: its search field and one row.
const LIVE_LIST_LEAST: Rems = Rems(4.);

/// The least the panel takes with a source: the switch and the source
/// (4½), [`LIVE_LIST_LEAST`], both controls and the note (6½), and room for
/// rounding. At 175% in 720×480 it covers the panel's button.
const SOURCE_PANEL_LEAST: Rems = Rems(16.);

/// The least the panel takes with [`LIST_LEAST`] and a bar over and under it.
const PANEL_LEAST: Rems = Rems(14.);

/// What the panel takes with its whole list and the session's levels.
const PANEL_WHOLE: Rems = Rems(25.);

/// The least a phone's page leaves for the bars: the switch (2¼), the search
/// field with one row (4), the session's levels (2½), and room for rounding.
const BARS_LEAST: Rems = Rems(9.);

/// What the panel's search field says it finds.
const SEARCH: &str = "Search models, providers or runtimes";

/// The gap Kit's popover leaves between its button and the panel, by
/// default.
const POPOVER_OFFSET: Rems = space::PART;

/// Where the panel's button was last drawn, which caps the panel's height
/// to the room beside it: above it, or from Settings, on the side with more.
#[derive(Default)]
pub(super) struct Room {
    /// The panel's button, in the window.
    button: Cell<Option<Bounds<Pixels>>>,
}

impl Room {
    /// Notes where the panel's button was drawn, and draws again when it
    /// moved, so an open panel follows a resize or a new UI scale at once.
    pub(super) fn button_drawn(&self, bounds: Bounds<Pixels>, window: &mut Window) {
        if self.button.replace(Some(bounds)) != Some(bounds) {
            window.request_animation_frame();
        }
    }

    /// The button's corner that a panel opened from Settings hangs from.
    pub(super) fn opens_from(&self, window: &Window) -> Anchor {
        match self.side(PANEL_WHOLE, window) {
            Side::Below => Anchor::TopRight,
            Side::Above => Anchor::BottomRight,
        }
    }

    /// Where a setting's list opens.
    pub(super) fn list_side(&self, window: &Window) -> Side {
        self.side(FIELD_LEAST, window)
    }

    /// Under the button, unless there is less room than `least` there and
    /// more above.
    fn side(&self, least: Rems, window: &Window) -> Side {
        let (Some(below), Some(above)) = (
            self.beside(Side::Below, window),
            self.beside(Side::Above, window),
        ) else {
            return Side::Below;
        };
        if below < least.to_pixels(window.rem_size()).min(above) {
            Side::Above
        } else {
            Side::Below
        }
    }

    /// The most that fits at `side` of the button: the room there, less
    /// [`POPOVER_OFFSET`], the surface's padding, and what Kit's popup keeps
    /// clear at the window's edge ([`kept_clear`]).
    fn beside(&self, side: Side, window: &Window) -> Option<Pixels> {
        let rem = window.rem_size();
        let button = self.button.get()?;
        let clear = kept_clear(window);
        let room = match side {
            Side::Below => window.viewport_size().height - button.bottom() - clear.bottom,
            Side::Above => button.top() - clear.top,
        };
        Some(room - (POPOVER_OFFSET + PANEL_INSET * 2.).to_pixels(rem))
    }

    /// The button's width, once drawn.
    pub(super) fn width(&self) -> Option<Pixels> {
        self.button.get().map(|button| button.size.width)
    }

    /// Whether a list `width` wide fits from the button's left edge; else it
    /// keeps to its right edge.
    pub(super) fn fits_rightwards(&self, width: Pixels, window: &Window) -> bool {
        let most = window.viewport_size().width - kept_clear(window).right;
        (self.button.get()).is_none_or(|button| button.left() + width <= most)
    }

    /// The most the panel's content takes: the room beside the button.
    ///
    /// On a phone's page too short for the panel there, or from Settings in
    /// a window that is, the most is what the whole window has room for,
    /// over the button.
    fn most_height(&self, place: Place, window: &Window) -> Option<Pixels> {
        let rem = window.rem_size();
        let side = match place {
            Place::Settings => self.side(PANEL_WHOLE, window),
            Place::Composer => Side::Above,
        };
        let beside = self.beside(side, window)?;
        let covers = Fits::of(window) == Fits::Page || place == Place::Settings;
        Some(if covers && beside < PANEL_LEAST.to_pixels(rem) {
            popup_room(window).height - (PANEL_INSET * 2.).to_pixels(rem)
        } else {
            beside
        })
    }
}

/// Where a panel opens from its button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Side {
    Below,
    Above,
}

/// What Kit's popup keeps clear of each edge of the window: an 8 px margin,
/// past the shadow a window with client-side decorations draws there
/// unless that edge is tiled (gpui-base's `positioner.rs`, `frame_insets`).
#[expect(
    clippy::disallowed_methods,
    reason = "Kit's popup margin is a fixed 8 px"
)]
fn kept_clear(window: &Window) -> Edges<Pixels> {
    let inset = window.client_inset().unwrap_or_default();
    let frame = |tiled: bool| if tiled { Pixels::default() } else { inset };
    let frame = match window.window_decorations() {
        Decorations::Client { tiling } => Edges {
            top: frame(tiling.top),
            right: frame(tiling.right),
            bottom: frame(tiling.bottom),
            left: frame(tiling.left),
        },
        Decorations::Server => Edges::default(),
    };
    frame + Edges::all(px(8.))
}

/// How wide the panel's content is: [`PANEL_WIDTH`] with its padding, or
/// what a narrower window leaves Kit's popup, so the panel never runs off
/// the window.
pub(super) fn content_width(window: &Window) -> Pixels {
    let rem = window.rem_size();
    let clear = kept_clear(window);
    let room = window.viewport_size().width - clear.left - clear.right;
    PANEL_WIDTH.to_pixels(rem).min(room) - (PANEL_INSET * 2.).to_pixels(rem)
}

/// Whether the session's reasoning and fast mode take a change.
#[derive(Clone, Debug)]
pub(super) enum Band {
    Open,
    /// The session takes no change now.
    Off,
    /// A switch of the model waits, to one whose levels the daemon doesn't
    /// list: they take a change once it is done, and say so.
    AfterSwitch,
    /// A switch of the model waits, to one that takes `levels`, of which
    /// it will run at `current`: the levels pick the one it runs at, and
    /// fast mode waits for the switch.
    ForSwitch {
        levels: Vec<ReasoningLevel>,
        current: Option<ReasoningLevel>,
    },
}

impl Band {
    /// Whether the reasoning levels take a change: the new model's while
    /// a switch to one whose levels are known waits, none while another
    /// switch waits, or while the session takes no change.
    fn levels_availability(&self) -> Availability {
        match self {
            Self::Open | Self::ForSwitch { .. } => Availability::Enabled,
            Self::Off | Self::AfterSwitch => Availability::Disabled,
        }
    }
}

/// What the panel shows besides the list, read from the settings as the
/// panel button renders.
pub(super) struct Panel {
    /// The switch over the list, while the sessions it starts can be
    /// chosen for: their choice, and whose model the list picks.
    pub(super) started: Option<(Shown, Picking)>,
    /// What its model is for, which the foot says.
    pub(super) reach: Reach,
    pub(super) place: Place,
    /// A lead or another session, which names the switch's tab for its
    /// own model.
    pub(super) kind: Kind,
    pub(super) applies: Applies,
    pub(super) availability: Availability,
    pub(super) band: Band,
    /// The session's runtime sets its model's reasoning and fast mode
    /// itself, as Claude Code and Antigravity do: no band for them.
    pub(super) sets_own_reasoning: bool,
    /// The options of the session's agent a person chooses, in the band of
    /// a runtime that sets its own reasoning.
    pub(super) runtime_options: Option<OptionsView>,
    pub(super) room: Rc<Room>,
    /// Around all its controls.
    pub(super) focus: FocusHandle,
}

/// The panel's content: the switch that says whose model the list picks,
/// the list, the band of what goes with the choice, and what it is for.
/// `options` are `None` for a session still to open.
pub(super) fn render_panel(
    models: &Entity<ListState<ModelList>>,
    options: Option<&SessionOptions>,
    panel: &Panel,
    settings: &WeakEntity<SessionSettings>,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement {
    let (typed, word) = (settings.clone(), settings.clone());
    let width = content_width(window);
    // A window resized or scaled with the panel open wraps its reasons anew.
    models.update(cx, |list, cx| {
        if list.delegate_mut().rewrap(window, cx) {
            cx.notify();
        }
    });
    let scope = panel
        .started
        .as_ref()
        .map(|(_, picking)| scope_switch(*picking, panel.kind, settings, window, cx));
    let source = match &panel.started {
        Some((shown, Picking::Started)) => {
            started::source_row(shown, panel.availability, settings, cx)
        }
        _ => None,
    };
    let live = matches!(panel.started, Some((_, Picking::Started)))
        && panel.applies == Applies::NewChildren;
    let mut height = panel.room.most_height(panel.place, window);
    if source.is_some() {
        let clear = kept_clear(window);
        let room = window.viewport_size().height
            - clear.top
            - clear.bottom
            - (PANEL_INSET * 2.).to_pixels(window.rem_size());
        let least = SOURCE_PANEL_LEAST.to_pixels(window.rem_size()).min(room);
        height = height.map(|above| above.max(least));
    }
    let foot = match &panel.started {
        Some((_, Picking::Started)) => None,
        _ => reach_row(&panel.reach, settings, cx),
    };
    let around = if foot.is_some() {
        FOOT_GAP
    } else {
        space::PART
    };
    let band = match &panel.started {
        Some((started, Picking::Started)) => Some(
            started::render_band(started, panel, settings, width, window, cx).into_any_element(),
        ),
        _ if panel.sets_own_reasoning => (panel.runtime_options.as_ref())
            .map(|view| runtime_options::render_band(view, settings, window, cx)),
        _ => options.and_then(|options| {
            own_band(options, &panel.band, settings, (width, around), window, cx)
        }),
    };
    let on_page = Fits::of(window) == Fits::Page;
    // Under a phone's keyboard, which the search raised, the list alone.
    let list_alone =
        on_page && height.is_some_and(|height| height < BARS_LEAST.to_pixels(window.rem_size()));
    let least = if list_alone {
        Rems::default()
    } else if live || on_page || foot.is_some() {
        LIVE_LIST_LEAST
    } else {
        LIST_LEAST
    };
    let scope = scope.filter(|_| !list_alone);
    let source = source.filter(|_| !list_alone);
    let band = band.filter(|_| !list_alone);
    let foot = foot.filter(|_| !list_alone);
    v_flex()
        .id("config-panel-content")
        // The bars for child sessions can take more than a phone's page.
        .when(on_page, StatefulInteractiveElement::overflow_y_scroll)
        .test_support()
        .w(width)
        .when_some(height, Styled::max_h)
        // Room for a focus ring, which scrolling clips.
        .when(on_page, |this| {
            let around = (PANEL_INSET * 2.).to_pixels(window.rem_size());
            this.m(-PANEL_INSET)
                .p(PANEL_INSET)
                .w(width + around)
                .when_some(height, |this, height| this.max_h(height + around))
        })
        .track_focus(&panel.focus)
        // A drag of a model group that drops anywhere but on another
        // group's label ends there: the groups fold as they were.
        .on_mouse_up(MouseButton::Left, end_drag(models))
        .on_mouse_up_out(MouseButton::Left, end_drag(models))
        // Typing searches, whichever control of the panel was used last.
        .on_key_down(move |event: &KeyDownEvent, window, cx| {
            let took = typed
                .update(cx, |this, cx| this.type_into_search(event, window, cx))
                .unwrap_or(false);
            if took {
                cx.stop_propagation();
            }
        })
        .on_action(move |_: &StartWord, window, cx| {
            let _ = word.update(cx, |this, cx| this.start_word(window, cx));
        })
        .children(scope)
        .children(source)
        .child(
            // The one part that gives way to a short window.
            div()
                .h(list_height(models, Side::Above, cx))
                .min_h(least)
                .child(List::new(models).search_placeholder(SEARCH)),
        )
        .children(band)
        .children(foot)
}

/// The panel's foot, which says what the model picked is for, and from a
/// bot's Rho chat goes to those of its channels.
///
/// Its button is drawn as the levels above it are ([`segmented`]), at the
/// same height, and goes under the text where both don't fit on a line.
fn reach_row(reach: &Reach, settings: &WeakEntity<SessionSettings>, cx: &App) -> Option<Div> {
    let (says, bot) = match reach {
        Reach::Session => return None,
        Reach::Chat(bot) => ("Only for this chat", Some(bot.clone())),
        Reach::Channel => ("Only for this channel", None),
    };
    let channels = bot.map(|bot| {
        let settings = settings.clone();
        Button::new("config-channel-models")
            .outline()
            .border_color(cx.theme().border)
            .bg(cx.theme().transparent)
            .with_size(CHROME)
            .flex_shrink_0()
            .ml_auto()
            .label("Channel models…")
            .on_click(move |_, _, cx| {
                let _ = settings.update(cx, |this, cx| {
                    this.close_panel(cx);
                    cx.emit(SettingsEvent::ChannelModels(bot.clone()));
                });
            })
    });
    let says = div()
        .id("config-reach")
        .test_support()
        .aria_label(says)
        .flex_shrink_0()
        .child(says);
    Some(
        div()
            .flex_shrink_0()
            .border_t_1()
            .border_color(cx.theme().border)
            .child(
                h_flex()
                    .px(space::PART)
                    .pt(FOOT_GAP)
                    // The panel's own inset makes up the rest.
                    .pb(Rems(FOOT_GAP.0 - PANEL_INSET.0))
                    .flex_wrap()
                    .gap(space::SIBLING)
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(says)
                    .children(channels),
            ),
    )
}

/// The model list alone, as a setting's button opens it
/// ([`super::model_field`]), at `side` of it. Under the button it is as high
/// as the rows it shows; over it, as all it has, so that the search field
/// stays where it is as its matches change.
pub(super) fn render_list(
    models: &Entity<ListState<ModelList>>,
    search: &'static str,
    (room, side): (&Room, Side),
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement {
    let height = list_height(models, side, cx);
    v_flex()
        .id("model-field-list")
        .test_support()
        .w_full()
        .when_some(room.beside(side, window), Styled::max_h)
        .on_mouse_up(MouseButton::Left, end_drag(models))
        .on_mouse_up_out(MouseButton::Left, end_drag(models))
        .child(
            div()
                .h(height)
                .min_h_0()
                .child(List::new(models).search_placeholder(search)),
        )
}

/// How high the list is at `side` of its button: its search field and its
/// rows, over the button all of them, up to [`LIST_HEIGHT`].
fn list_height(models: &Entity<ListState<ModelList>>, side: Side, cx: &App) -> Rems {
    let list = models.read(cx).delegate();
    let rows = match side {
        Side::Below => list.shown_rows(),
        Side::Above => list.all_rows(),
    };
    let rows = f32::from(u16::try_from(rows).unwrap_or(u16::MAX));
    Rems((SEARCH_HEIGHT.0 + rows * LIST_ROW.0).min(LIST_HEIGHT.0))
}

/// Ends the drag of a model group, if one is on, wherever the mouse
/// goes up.
fn end_drag(
    models: &Entity<ListState<ModelList>>,
) -> impl Fn(&MouseUpEvent, &mut Window, &mut App) + 'static {
    let models = models.downgrade();
    move |_, window, cx| {
        let _ = models.update(cx, |list, cx| {
            if list.delegate_mut().end_drag(window, cx) {
                cx.notify();
            }
        });
    }
}

/// The switch over the list, in two equal halves: the session's own
/// model, or the sessions it starts'.
fn scope_switch(
    picking: Picking,
    kind: Kind,
    settings: &WeakEntity<SessionSettings>,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement {
    let settings = settings.clone();
    let own = match kind {
        Kind::Lead => "Lead session",
        Kind::Session => "This session",
    };
    let halves = [
        ("config-scope-own", own, Picking::Own),
        ("config-scope-started", started::TAB, Picking::Started),
    ];
    let items = halves.map(|(id, label, half)| {
        let settings = settings.clone();
        // A click hands the keyboard to the search; the arrow keys keep it
        // on the switch, to move back.
        let pick = move |event: &ClickEvent, window: &mut Window, cx: &mut App| {
            let _ = settings.update(cx, |this, cx| {
                this.set_picking(half, window, cx);
                if !event.is_keyboard() {
                    this.focus_search(window, cx);
                }
            });
        };
        segmented::item(id, label, (half, picking), Some(pick), window, cx).flex_1()
    });
    div()
        .flex_shrink_0()
        .pb(space::PART)
        .child(segmented::group("config-scope", "Whose model", items).w_full())
}

/// The band under the session's own list: its model's reasoning levels,
/// side by side however many, and fast mode, where it has either. The
/// levels are a menu instead where the band is too narrow for them all
/// ([`segmented::fits`]). While a switch waits to a model whose levels
/// are known, the levels are that model's. It is `width` wide, with `around`
/// over and under its controls.
fn own_band(
    options: &SessionOptions,
    band: &Band,
    settings: &WeakEntity<SessionSettings>,
    (width, around): (Pixels, Rems),
    window: &mut Window,
    cx: &mut App,
) -> Option<AnyElement> {
    let reasoning = match band {
        Band::ForSwitch { levels, current } => {
            (!levels.is_empty()).then_some((levels.as_slice(), *current))
        }
        Band::Open | Band::Off | Band::AfterSwitch => options
            .reasoning()
            .map(|reasoning| (reasoning.available(), Some(reasoning.current()))),
    };
    let fast_mode = options.fast_mode();
    if reasoning.is_none() && fast_mode.is_none() {
        return None;
    }
    let availability = band.levels_availability();
    // Fast mode waits for any switch: the new model's isn't known.
    let fast_off = !matches!(band, Band::Open);
    let rem = window.rem_size();
    let beside = (space::PART * 2.).to_pixels(rem)
        + fast_mode.map_or(Pixels::default(), |_| {
            rems(segmented::SQUARE.0 + space::PART.0).to_pixels(rem)
        });
    let room = width - beside;
    let fast_toggle = fast_mode.map(|on| {
        // Give the icon its name only if no level has to move into a menu.
        let show_name = reasoning.is_none_or(|(levels, _)| {
            let labels = levels.iter().map(|level| level.label());
            segmented::fits(labels.chain(["Fast mode"]), room, window, cx)
        });
        let settings = settings.clone();
        Toggle::new("config-fast_mode")
            .ghost()
            .with_size(CHROME)
            .icon(Lucide::Zap)
            .when(show_name, |toggle| {
                toggle.gap(space::PART).label("Fast mode")
            })
            .tooltip("Fast mode")
            .checked(on)
            .disabled(fast_off)
            // Kit's toggle doesn't dim when disabled (gpui-component
            // 1.1.0's `button/toggle.rs`).
            .when(fast_off, |toggle| toggle.opacity(DISABLED_OPACITY))
            .on_click(move |on: &bool, window, cx| {
                let _ = settings.update(cx, |this, cx| {
                    this.request(Change::Own(OptionChange::FastMode(*on)), window, cx);
                });
            })
    });
    let levels = reasoning.map(|(levels, current)| {
        let choices = levels
            .iter()
            .map(|&level| LevelChoice {
                label: level.label(),
                id: reasoning_id(level),
                value: Some(level),
                change: Change::Own(OptionChange::Reasoning(level)),
            })
            .collect();
        let row = LevelRow {
            id: "config-reasoning",
            current,
            choices,
            availability,
        };
        reasoning_row(row, settings, room, window, cx)
    });
    Some(
        div()
            .flex_shrink_0()
            .border_t_1()
            .border_color(cx.theme().border)
            .child(
                h_flex()
                    .px(space::PART)
                    .py(around)
                    .gap(space::PART)
                    .children(levels)
                    .children(fast_toggle.map(Styled::ml_auto)),
            )
            .when(matches!(band, Band::AfterSwitch), |this| {
                this.child(started::note(
                    "config-band-waiting",
                    "Set after the switch.",
                    cx.theme().muted_foreground,
                ))
            })
            .into_any_element(),
    )
}

/// A row of reasoning levels to choose from, the one of value `current`
/// checked: the session's, or the sessions it starts'.
pub(super) struct LevelRow<T> {
    /// The row's element id, and its items' prefix: `<id>-<item's id>`.
    pub(super) id: &'static str,
    pub(super) current: T,
    pub(super) choices: Vec<LevelChoice<T>>,
    pub(super) availability: Availability,
}

/// One entry of a [`LevelRow`].
pub(super) struct LevelChoice<T> {
    pub(super) label: &'static str,
    pub(super) id: &'static str,
    pub(super) value: T,
    pub(super) change: Change,
}

/// `row`'s choices side by side, each named "Reasoning, <level>" to
/// assistive technology, where they fit in `room` ([`segmented::fits`]);
/// else a menu, from a button naming the checked one.
pub(super) fn reasoning_row<T: PartialEq + Copy>(
    row: LevelRow<T>,
    settings: &WeakEntity<SessionSettings>,
    room: Pixels,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let LevelRow {
        id,
        current,
        choices,
        availability,
    } = row;
    let labels = choices.iter().map(|choice| choice.label);
    if !segmented::fits(labels, room, window, cx) {
        let named = choices.iter().find(|choice| choice.value == current);
        let label = named.map_or("Choose level", |choice| choice.label);
        let entries = choices
            .into_iter()
            .map(|choice| MenuChoice {
                label: choice.label.into(),
                checked: choice.value == current,
                change: choice.change,
            })
            .collect();
        return choice_menu(
            Button::new(id)
                .ghost()
                .with_size(CHROME)
                .label(label)
                .accessibility_label(format!("Reasoning, {label}"))
                .dropdown_caret(true),
            availability,
            Anchor::BottomLeft,
            entries,
            settings,
        )
        .into_any_element();
    }
    let items: Vec<_> = choices
        .into_iter()
        .map(|choice| {
            let settings = settings.clone();
            let change = choice.change;
            let pick = move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                let _ = settings.update(cx, |this, cx| {
                    this.request(change.clone(), window, cx);
                });
            };
            segmented::item(
                format!("{id}-{}", choice.id),
                choice.label,
                (choice.value, current),
                (availability != Availability::Disabled).then_some(pick),
                window,
                cx,
            )
            .accessibility_label(format!("Reasoning, {}", choice.label))
            // Grown from its content, as `segmented::fits` measures.
            .flex_grow(1.)
        })
        .collect();
    segmented::group(id, "Reasoning", items)
        .flex_1()
        .min_w_0()
        .into_any_element()
}

pub(super) fn reasoning_id(level: ReasoningLevel) -> &'static str {
    match level {
        ReasoningLevel::Off => "off",
        ReasoningLevel::Minimal => "minimal",
        ReasoningLevel::Low => "low",
        ReasoningLevel::Medium => "medium",
        ReasoningLevel::High => "high",
        ReasoningLevel::Xhigh => "xhigh",
        ReasoningLevel::Max => "max",
    }
}
