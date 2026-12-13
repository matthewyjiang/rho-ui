//! The model browser and the adjustments for its current scope. Wide
//! panels keep the target and controls beside the results. In tight spaces
//! the list yields height to a compact strip of the same adjustments.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _, Toggle, ToggleVariants as _},
    h_flex,
    label::Label,
    list::{List, ListState},
    switch::Switch,
    v_flex, ActiveTheme as _, Disableable as _, Sizable as _, StyledExt as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, rems, Anchor, AnyElement, App, ClickEvent, Decorations, Edges, Entity,
    InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton, MouseUpEvent,
    ParentElement as _, Pixels, Rems, SharedString, StatefulInteractiveElement as _, Styled,
    WeakEntity, Window,
};
use rho_ui_core::{Kind, OptionChange, ReasoningLevel, SessionOptions};

use super::model_list::ModelList;
use super::runtime_options::{self, OptionsView};
use super::started::{self, Applies, Shown};
use super::{choice_menu, Availability, Change, MenuChoice, Picking, SessionSettings};
use crate::design::{space, CHROME, DISABLED_OPACITY};
use crate::segmented;

/// One column fits the model search and five reasoning levels even at
/// 175% in the narrowest window. A second column takes the adjustments
/// when both fit without shrinking the model list.
const PANEL_WIDTH: Rems = Rems(28.);

/// The panel's edge to its parts: the list's rows, the search field and
/// the bands, whose hairlines it insets alike.
pub(super) const PANEL_INSET: Rems = space::PART;

/// The most the model list takes, with its search field: ten rows.
const LIST_HEIGHT: Rems = Rems(22.);

/// The least the model list takes when the window leaves less: its search
/// field and three rows. A window shorter still lets the panel cover its
/// button rather than hide a bar.
const LIST_LEAST: Rems = Rems(8.);

/// The gap Kit's popover leaves between its button and the panel, by
/// default.
const POPOVER_OFFSET: Rems = space::PART;

/// Where the panel's button was last drawn, which caps the panel's height
/// to the room above it.
#[derive(Default)]
pub(super) struct Room {
    /// The top of the panel's button, in the window.
    button_top: Cell<Option<Pixels>>,
}

impl Room {
    /// Notes where the panel's button was drawn, and draws again when it
    /// moved, so an open panel follows a resize or a new UI scale at once.
    pub(super) fn button_drawn(&self, top: Pixels, window: &mut Window) {
        if self.button_top.replace(Some(top)) != Some(top) {
            window.request_animation_frame();
        }
    }

    /// The most the panel's content takes: the room above the button, less
    /// [`POPOVER_OFFSET`], the surface's padding, and what Kit's popup keeps
    /// clear at the window's top ([`kept_clear`]).
    fn most_height(&self, window: &Window) -> Option<Pixels> {
        let top = self.button_top.get()?;
        Some(
            top - POPOVER_OFFSET.to_pixels(window.rem_size())
                - (PANEL_INSET * 2.).to_pixels(window.rem_size())
                - kept_clear(window).top,
        )
    }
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
    pub(super) title: (SharedString, SharedString),
    pub(super) mode_fixed: Option<SharedString>,
    /// The switch over the list, while the sessions it starts can be
    /// chosen for: their choice, and whose model the list picks.
    pub(super) started: Option<(Shown, Picking)>,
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
}

/// The panel's content: the switch that says whose model the list picks,
/// the list, and the band of what goes with the choice.
pub(super) fn render_panel(
    models: &Entity<ListState<ModelList>>,
    options: &SessionOptions,
    panel: &Panel,
    settings: &WeakEntity<SessionSettings>,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement {
    let typed = settings.clone();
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
    let rem = window.rem_size();
    let most = panel.room.most_height(window);
    let layout = Layout::for_window(most, window);
    let split = layout == Layout::Split;
    let controls = if split {
        width - (space::GROUP * 2.).to_pixels(rem)
    } else {
        width
    };
    let child = panel
        .started
        .as_ref()
        .filter(|(_, picking)| *picking == Picking::Started);
    let band = match child {
        Some((started, _)) => Some(
            started::render_band(started, panel, options, settings, controls, window, cx)
                .into_any_element(),
        ),
        None if panel.sets_own_reasoning => panel
            .runtime_options
            .as_ref()
            .map(|view| runtime_options::render_band(view, settings, window, cx)),
        None => own_band(options, &panel.band, settings, controls, layout, window, cx),
    };
    let browser = div()
        .id("config-browser")
        .test_support()
        .w(width)
        .min_h(LIST_LEAST)
        .child(List::new(models).search_placeholder("Search models, providers or runtimes"));
    let content = if split {
        let mode = options
            .permission_mode()
            .filter(|_| child.is_none())
            .map(|modes| {
                started::band(
                    "Permission mode",
                    super::mode_menu(
                        modes,
                        panel.availability,
                        panel.mode_fixed.clone(),
                        settings,
                        super::ModeButton::Inspector,
                        cx,
                    ),
                    cx,
                )
            });
        let inspector = inspector(panel, width, band, mode, cx);
        h_flex()
            .items_stretch()
            .h(LIST_HEIGHT)
            .min_h(LIST_LEAST)
            .child(browser)
            .child(inspector)
            .into_any_element()
    } else {
        v_flex()
            .min_h_0()
            .child(browser.h(LIST_HEIGHT))
            .children(band)
            .into_any_element()
    };
    v_flex()
        .id("config-panel-content")
        .test_support()
        .w(if split { width * 2. } else { width })
        .when_some(most, Styled::max_h)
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
        .children(scope.map(|scope| {
            h_flex()
                .justify_center()
                .pb(space::PART)
                .child(div().w(width).child(scope))
        }))
        .child(content)
}

fn inspector(
    panel: &Panel,
    width: Pixels,
    band: Option<AnyElement>,
    mode: Option<impl IntoElement>,
    cx: &App,
) -> impl IntoElement {
    let (runtime, name) = &panel.title;
    v_flex()
        .id("config-adjustments")
        .overflow_y_scroll()
        .w(width)
        .bg(cx.theme().secondary)
        .rounded(cx.theme().radius)
        .p(space::GROUP)
        .gap(space::SIBLING)
        .child(
            v_flex()
                .gap(space::PART)
                .child(
                    Label::new(runtime.clone())
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .truncate(),
                )
                .child(
                    div()
                        .id("config-adjustment-target")
                        .test_support()
                        .aria_label(name.clone())
                        .text_lg()
                        .font_semibold()
                        .truncate()
                        .child(name.clone()),
                ),
        )
        .children(band)
        .children(mode)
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
        Kind::Lead => "Lead Session",
        Kind::Session => "This Session",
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
        .child(segmented::group("config-scope", "Whose model", items).w_full())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Layout {
    Compact,
    Split,
}

impl Layout {
    fn for_window(most: Option<Pixels>, window: &Window) -> Self {
        let clear = kept_clear(window);
        let rem = window.rem_size();
        if window.viewport_size().width - clear.left - clear.right
            >= (PANEL_WIDTH * 2.).to_pixels(rem)
            && most.is_some_and(|height| height >= LIST_HEIGHT.to_pixels(rem))
        {
            Self::Split
        } else {
            Self::Compact
        }
    }
}

fn reasoning_for<'a>(
    options: &'a SessionOptions,
    band: &'a Band,
) -> Option<(&'a [ReasoningLevel], Option<ReasoningLevel>)> {
    match band {
        Band::ForSwitch { levels, current } => {
            (!levels.is_empty()).then_some((levels.as_slice(), *current))
        }
        Band::Open | Band::Off | Band::AfterSwitch => options
            .reasoning()
            .map(|reasoning| (reasoning.available(), Some(reasoning.current()))),
    }
}

/// The band under the session's own list: its model's reasoning levels,
/// side by side however many, and fast mode, where it has either. The
/// levels are a menu instead where the band is too narrow for them all
/// ([`segmented::fits`]). While a switch waits to a model whose levels
/// are known, the levels are that model's.
fn own_band(
    options: &SessionOptions,
    band: &Band,
    settings: &WeakEntity<SessionSettings>,
    width: Pixels,
    layout: Layout,
    window: &mut Window,
    cx: &mut App,
) -> Option<AnyElement> {
    let reasoning = reasoning_for(options, band);
    let split = layout == Layout::Split;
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
    let mut room = if split {
        width - (space::PART * 2.).to_pixels(rem)
    } else {
        width - beside
    };
    let fast_toggle = fast_mode.map(|on| {
        let settings = settings.clone();
        let change = move |on: &bool, window: &mut Window, cx: &mut App| {
            let _ = settings.update(cx, |this, cx| {
                this.request(Change::Own(OptionChange::FastMode(*on)), window, cx);
            });
        };
        if split {
            return started::band(
                "Fast mode",
                Switch::new("config-fast_mode")
                    .accessibility_label("Fast mode")
                    .checked(on)
                    .disabled(fast_off)
                    .on_change(change),
                cx,
            )
            .into_any_element();
        }
        let show_name = reasoning.is_none_or(|(levels, _)| {
            let labels = levels.iter().map(|level| level.label());
            segmented::fits(labels.chain(["Fast mode"]), room, window, cx)
        });
        if show_name {
            room -= segmented::required_width(["Fast mode"], window, cx);
        }
        Toggle::new("config-fast_mode")
            .outline()
            .with_size(CHROME)
            .icon(Lucide::Zap)
            .when(show_name, |toggle| {
                toggle.gap(space::PART).label("Fast mode")
            })
            .tooltip("Fast mode")
            .checked(on)
            .disabled(fast_off)
            .when(fast_off, |toggle| toggle.opacity(DISABLED_OPACITY))
            .on_click(change)
            .ml_auto()
            .into_any_element()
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
                    .when(split, |this| this.flex_col().items_stretch())
                    .p(space::PART)
                    .gap(space::PART)
                    .children(levels.map(|levels| h_flex().flex_grow(1.).min_w_0().child(levels)))
                    .children(fast_toggle),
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
    let needed = segmented::required_width(choices.iter().map(|choice| choice.label), window, cx);
    if needed > room {
        let named = choices.iter().find(|choice| choice.value == current);
        let label = named.map_or_else(
            || "Reasoning".to_owned(),
            |choice| format!("Reasoning: {}", choice.label),
        );
        let entries = choices
            .into_iter()
            .map(|choice| MenuChoice {
                label: choice.label.into(),
                checked: choice.value == current,
                change: choice.change,
            })
            .collect();
        return choice_menu(
            Button::new(id).ghost().with_size(CHROME).label(label),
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
    let group = segmented::group(id, "Reasoning", items).flex_1().min_w_0();
    let caption = segmented::required_width(["Reasoning"], window, cx);
    h_flex()
        .flex_1()
        .min_w_0()
        .gap(space::SIBLING)
        .when(needed + caption <= room, |row| {
            row.child(Label::new("Reasoning").text_sm().flex_shrink_0())
        })
        .child(group)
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
