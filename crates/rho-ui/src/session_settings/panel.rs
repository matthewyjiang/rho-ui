//! The settings panel's layout: the switch over the model list that says
//! whose model it picks, the list, and the band under it of what goes with
//! the choice: the session's reasoning and fast mode, or the mode of the
//! sessions it starts ([`started`]). The list takes the height the window
//! leaves above the panel's button, so both bars always show.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Toggle, ToggleVariants as _},
    h_flex,
    list::{List, ListState},
    tab::{Tab, TabBar},
    v_flex, ActiveTheme as _, Disableable as _, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, rems, App, Decorations, Entity, InteractiveElement as _, IntoElement, KeyDownEvent,
    MouseButton, MouseUpEvent, ParentElement as _, Pixels, Rems, SharedString, Styled as _,
    WeakEntity, Window,
};
use rho_ui_core::{Choices, Kind, OptionChange, ReasoningLevel, SessionOptions};

use super::model_list::ModelList;
use super::started::{self, Applies, Shown};
use super::{Availability, Change, Picking, SessionSettings};
use crate::design::{space, CHROME};

/// The width of the settings panel, which the list fills: ten rows of
/// model names (Claude Fable 5.2, Kimi K3) with room for a provider id.
pub(super) const PANEL_WIDTH: Rems = Rems(26.);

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
    /// [`POPOVER_OFFSET`], the surface's padding, and the margin Kit's popup
    /// keeps from the window's top: 8 px, past the shadow a window with
    /// client-side decorations draws there unless it is tiled (gpui-base's
    /// `positioner.rs`, `frame_insets`).
    #[expect(
        clippy::disallowed_methods,
        reason = "Kit's popup margin is a fixed 8 px"
    )]
    fn most_height(&self, window: &Window) -> Option<Pixels> {
        let rem = window.rem_size();
        let frame = match window.window_decorations() {
            Decorations::Client { tiling } if !tiling.top => {
                window.client_inset().unwrap_or_default()
            }
            _ => Pixels::default(),
        };
        let top = self.button_top.get()?;
        Some(
            top - POPOVER_OFFSET.to_pixels(rem)
                - (PANEL_INSET * 2.).to_pixels(rem)
                - frame
                - px(8.),
        )
    }
}

/// What the panel shows besides the list, read from the settings as the
/// panel button renders.
pub(super) struct Panel {
    /// The switch over the list, while the sessions it starts can be
    /// chosen for: their choice, and whose model the list picks.
    pub(super) started: Option<(Shown, Picking)>,
    /// A lead or another session, which names the switch's tab for its
    /// own model.
    pub(super) kind: Kind,
    pub(super) applies: Applies,
    pub(super) availability: Availability,
    /// Whether the session's reasoning and fast mode take a change.
    pub(super) band: Availability,
    /// The session's runtime sets its model's reasoning and fast mode
    /// itself, as Claude Code and Antigravity do: no band for them.
    pub(super) sets_own_reasoning: bool,
    pub(super) room: Rc<Room>,
}

/// The panel's content: the switch that says whose model the list picks,
/// the list, and the band of what goes with the choice.
pub(super) fn render_panel(
    models: &Entity<ListState<ModelList>>,
    options: &SessionOptions,
    panel: &Panel,
    settings: &WeakEntity<SessionSettings>,
    window: &Window,
    cx: &App,
) -> impl IntoElement {
    let typed = settings.clone();
    v_flex()
        .id("config-panel-content")
        .test_support()
        .w(rems(PANEL_WIDTH.0 - 2. * PANEL_INSET.0))
        .when_some(panel.room.most_height(window), |this, most| {
            this.max_h(most)
        })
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
        .when_some(panel.started.as_ref(), |this, (_, picking)| {
            this.child(scope_switch(*picking, panel.kind, settings))
        })
        .child(
            // The one part that gives way to a short window.
            div()
                .h(LIST_HEIGHT)
                .min_h(LIST_LEAST)
                .child(List::new(models).search_placeholder("Search models")),
        )
        .map(|this| match &panel.started {
            Some((started, Picking::Started)) => this.child(started::render_band(
                started,
                panel.applies,
                options,
                panel.availability,
                settings,
                cx,
            )),
            _ => this.children(
                (!panel.sets_own_reasoning)
                    .then(|| own_band(options, panel.band, settings, cx))
                    .flatten(),
            ),
        })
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
) -> impl IntoElement {
    let settings = settings.clone();
    let own = match kind {
        Kind::Lead => "Lead Session",
        Kind::Session => "This Session",
    };
    let tab = |id: &'static str, label: &'static str| {
        Tab::new()
            .flex_1()
            .aria_label(label)
            .child(div().id(id).test_support().child(label))
    };
    div().flex_shrink_0().pb(space::PART).child(
        TabBar::new("config-scope")
            .segmented()
            .with_size(CHROME)
            .w_full()
            .selected_index(match picking {
                Picking::Own => 0,
                Picking::Started => 1,
            })
            .child(tab("config-scope-own", own))
            .child(tab("config-scope-started", started::TAB))
            .on_click(move |ix: &usize, window, cx| {
                let picking = if *ix == 0 {
                    Picking::Own
                } else {
                    Picking::Started
                };
                let _ = settings.update(cx, |this, cx| this.set_picking(picking, window, cx));
            }),
    )
}

/// The band under the session's own list: its model's reasoning levels,
/// side by side however many, and fast mode, where it has either.
fn own_band(
    options: &SessionOptions,
    availability: Availability,
    settings: &WeakEntity<SessionSettings>,
    cx: &App,
) -> Option<impl IntoElement> {
    let reasoning = options.reasoning();
    let fast_mode = options.fast_mode();
    if reasoning.is_none() && fast_mode.is_none() {
        return None;
    }
    let disabled = availability == Availability::Disabled;
    let fast_toggle = fast_mode.map(|on| {
        let settings = settings.clone();
        Toggle::new("config-fast_mode")
            .ghost()
            .with_size(CHROME)
            .icon(Lucide::Zap)
            .when(reasoning.is_none(), |toggle| toggle.label("Fast mode"))
            .tooltip("Fast mode")
            .checked(on)
            .disabled(disabled)
            .on_click(move |on: &bool, window, cx| {
                let _ = settings.update(cx, |this, cx| {
                    this.request(Change::Own(OptionChange::FastMode(*on)), window, cx);
                });
            })
    });
    Some(
        div()
            .flex_shrink_0()
            .border_t_1()
            .border_color(cx.theme().border)
            .child(
                h_flex()
                    .p(space::PART)
                    .gap(space::PART)
                    .children(
                        reasoning
                            .map(|reasoning| reasoning_levels(reasoning, availability, settings)),
                    )
                    .when(reasoning.is_none(), |this| this.child(div().flex_1()))
                    .children(fast_toggle),
            ),
    )
}

/// The reasoning levels the model offers, side by side.
fn reasoning_levels(
    reasoning: &Choices<ReasoningLevel>,
    availability: Availability,
    settings: &WeakEntity<SessionSettings>,
) -> impl IntoElement {
    let current = reasoning.current();
    let levels = reasoning.available().to_vec();
    let disabled = availability == Availability::Disabled;
    let settings = settings.clone();
    let selected = levels.iter().position(|&level| level == current);
    TabBar::new("config-reasoning")
        .segmented()
        // Kit's tab padding is fixed per size: at XSmall, seven full labels
        // still fit beside the fast toggle at 100% and 150% (measured 14 and
        // 24 px to spare); at Medium they overflow by 78 and 29.
        .xsmall()
        .flex_1()
        .min_w_0()
        .when_some(selected, TabBar::selected_index)
        .children(levels.iter().map(|&level| {
            Tab::new()
                .flex_1()
                .disabled(disabled)
                .aria_label(SharedString::from(format!("Reasoning, {}", level.label())))
                .child(
                    div()
                        .id(SharedString::from(format!(
                            "config-reasoning-{}",
                            reasoning_id(level)
                        )))
                        .test_support()
                        .child(level.label()),
                )
        }))
        .on_click(move |ix: &usize, window, cx| {
            let Some(&level) = levels.get(*ix) else {
                return;
            };
            let _ = settings.update(cx, |this, cx| {
                this.request(Change::Own(OptionChange::Reasoning(level)), window, cx);
            });
        })
}

fn reasoning_id(level: ReasoningLevel) -> &'static str {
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
