//! The settings panel's layout: the switch over the model list that says
//! whose model it picks, the list, and the band under it of what goes with
//! the choice: the session's reasoning and fast mode, or the mode of the
//! sessions it starts ([`started`]).

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _, Toggle, ToggleVariants as _},
    h_flex,
    label::Label,
    list::{List, ListState},
    tab::{Tab, TabBar},
    v_flex, ActiveTheme as _, Disableable as _, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, rems, Anchor, AnyElement, App, Div, Entity, InteractiveElement as _, IntoElement,
    KeyDownEvent, ParentElement as _, Rems, SharedString, StatefulInteractiveElement as _,
    Styled as _, WeakEntity, Window,
};
use rho_ui_core::{Choices, OptionChange, ReasoningLevel, SessionOptions};

use super::model_list::ModelList;
use super::started::{self, Applies, Shown};
use super::{choice_menu, Availability, Change, MenuChoice, Picking, SessionSettings};
use crate::design::{space, TOOL};

/// The width of the settings panel, which the list fills: ten rows of
/// model names (Claude Fable 5.2, Kimi K3) with room for a provider id,
/// and the reasoning band's four levels side by side.
pub(super) const PANEL_WIDTH: Rems = Rems(26.);

/// The panel's edge to its parts: the list's rows, the search field and
/// the bands, whose hairlines it insets alike.
pub(super) const PANEL_INSET: Rems = space::PART;

/// The width of the switch's tab for the session's own model: "This
/// session" at `text_sm`, with the tab's padding.
const OWN_TAB: Rems = Rems(7.);

/// The height of the model list, with its search field: ten rows.
const LIST_HEIGHT: Rems = Rems(22.);

/// The height of a band of controls over or under the list: a [`TOOL`]
/// control (1.5 rem) with [`space::SIBLING`] above and below.
const BAND_HEIGHT: Rems = Rems(2.5);

/// The most reasoning levels the band shows side by side. Four, "Extra
/// high" among them, fit beside the label and fast mode in the panel's
/// width; a model with more lists them in a menu.
const SIDE_BY_SIDE_LEVELS: usize = 4;

/// A band of controls on one centre line, its first one on the rows'
/// glyph lane.
pub(super) fn band() -> Div {
    h_flex()
        .h(BAND_HEIGHT)
        .px(space::SIBLING)
        .gap(space::SIBLING)
        .items_center()
}

/// What the panel shows besides the list, read from the settings as the
/// panel button renders.
pub(super) struct Panel {
    /// The switch over the list, while the sessions it starts can be
    /// chosen for: their choice, and whose model the list picks.
    pub(super) started: Option<(Shown, Picking)>,
    pub(super) applies: Applies,
    pub(super) availability: Availability,
    /// The session's runtime sets its model's reasoning and fast mode
    /// itself, as Claude Code and Antigravity do: no band for them.
    pub(super) sets_own_reasoning: bool,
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
        .w(rems(PANEL_WIDTH.0 - 2. * PANEL_INSET.0))
        // Typing searches, whichever control of the panel was used last.
        .on_key_down(move |event: &KeyDownEvent, window, cx| {
            let took = typed
                .update(cx, |this, cx| this.type_into_search(event, window, cx))
                .unwrap_or(false);
            if took {
                cx.stop_propagation();
            }
        })
        .when_some(panel.started.as_ref(), |this, (started, picking)| {
            this.child(scope_switch(*picking, started, settings, window))
        })
        .child(
            div()
                .h(LIST_HEIGHT)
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
                    .then(|| own_band(options, panel.availability, settings, cx))
                    .flatten(),
            ),
        })
}

/// The switch over the list: this session's model, or the sessions it
/// starts', whose tab names their model.
fn scope_switch(
    picking: Picking,
    started: &Shown,
    settings: &WeakEntity<SessionSettings>,
    window: &Window,
) -> impl IntoElement {
    let settings = settings.clone();
    // This session's tab fits its label; the other takes the rest of the
    // bar, where a long model name gives way.
    let rest = rems(PANEL_WIDTH.0 - 2. * PANEL_INSET.0 - 2. * space::PART.0 - OWN_TAB.0)
        .to_pixels(window.rem_size());
    let tab = |id: &'static str, label: SharedString, content: AnyElement| {
        Tab::new().child(
            div()
                .id(id)
                .test_support()
                .aria_label(label)
                .min_w_0()
                .child(content),
        )
    };
    let own: SharedString = "This session".into();
    div().p(space::PART).child(
        TabBar::new("config-scope")
            .segmented()
            .w_full()
            .max_width(rest)
            .selected_index(match picking {
                Picking::Own => 0,
                Picking::Started => 1,
            })
            .child(tab("config-scope-own", own.clone(), own.into_any_element()).w(OWN_TAB))
            .child(
                tab(
                    "config-scope-started",
                    started::tab_label(started),
                    started::tab_content(started),
                )
                .flex_1(),
            )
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

/// The band under the session's own list: its model's reasoning levels and
/// fast mode, where it has either.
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
    let theme = cx.theme();
    let disabled = availability == Availability::Disabled;
    let fast_toggle = fast_mode.map(|on| {
        let settings = settings.clone();
        Toggle::new("config-fast_mode")
            .ghost()
            .with_size(TOOL)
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
        div().border_t_1().border_color(theme.border).child(
            band()
                .when_some(reasoning, |this, reasoning| {
                    this.child(
                        Label::new("Reasoning")
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .flex_shrink_0(),
                    )
                    .child(reasoning_levels(reasoning, availability, settings))
                })
                .when(reasoning.is_none(), |this| this.child(div().flex_1()))
                .children(fast_toggle),
        ),
    )
}

/// The reasoning levels the model offers, side by side, or past
/// [`SIDE_BY_SIDE_LEVELS`] in a menu.
fn reasoning_levels(
    reasoning: &Choices<ReasoningLevel>,
    availability: Availability,
    settings: &WeakEntity<SessionSettings>,
) -> AnyElement {
    let current = reasoning.current();
    let levels = reasoning.available().to_vec();
    if levels.len() > SIDE_BY_SIDE_LEVELS {
        let choices = levels
            .iter()
            .map(|&level| MenuChoice {
                label: level.label().into(),
                checked: level == current,
                change: Change::Own(OptionChange::Reasoning(level)),
            })
            .collect();
        return h_flex()
            .flex_1()
            .justify_end()
            .child(choice_menu(
                Button::new("config-reasoning")
                    .ghost()
                    .with_size(TOOL)
                    .label(current.label()),
                availability,
                Anchor::BottomRight,
                choices,
                settings,
            ))
            .into_any_element();
    }
    let disabled = availability == Availability::Disabled;
    let settings = settings.clone();
    let selected = levels.iter().position(|&level| level == current);
    TabBar::new("config-reasoning")
        .segmented()
        .with_size(TOOL)
        .flex_1()
        .when_some(selected, TabBar::selected_index)
        .children(levels.iter().map(|&level| {
            Tab::new().flex_1().disabled(disabled).child(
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
        .into_any_element()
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
