//! The panel's part for the sessions a session starts: the scope switch's
//! label, which names their model, and the band under the list, with the
//! mode they open in. The list itself picks their model
//! ([`super::model_list::Target::Started`]). Each is `Default` until chosen.

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    label::Label,
    v_flex, ActiveTheme as _, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, Anchor, AnyElement, App, Hsla, InteractiveElement as _, IntoElement, ParentElement as _,
    Rems, SharedString, Styled as _, WeakEntity,
};
use rho_ui_core::{
    Choices, ModelChoice, ModelRef, Runtime, SessionOptions, StartedMode, StartedSessionChange,
    StartedSessionDefaults,
};

use super::model_list::glyph;
use super::panel::band;
use super::{choice_menu, Availability, Change, MenuChoice, SessionSettings};
use crate::design::{space, TOOL};

/// The first entry of the mode menu, and what the model is called while
/// none is chosen: the sessions take the config's.
const DEFAULT: &str = "Default";

/// When a change to the choice applies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Applies {
    /// At once, or no change is on its way.
    Now,
    /// When the session's turn under way ends: the sessions the turn starts
    /// until then open with the choice as it was.
    WhenTurnEnds,
}

/// What the sessions a session starts open with, as the panel names it.
pub(super) struct Shown {
    pub(super) defaults: StartedSessionDefaults,
    /// Their model: its label, or `Default` for their runtime's.
    pub(super) model: SharedString,
    /// Why their runtime can't run on the session's machine, in the
    /// daemon's words: each of them fails to start.
    pub(super) unavailable: Option<SharedString>,
}

/// The scope switch's label: what it chooses for, and what the sessions
/// run on, the runtime named when it isn't rho's.
pub(super) fn tab_label(shown: &Shown) -> SharedString {
    match shown.defaults.runtime() {
        Some(Runtime::Rho) => format!("{TAB} · {}", shown.model),
        Some(runtime) => format!("{TAB} · {} · {}", runtime.label(), shown.model),
        None => format!("{TAB} · another runtime"),
    }
    .into()
}

/// The runtime glyph's size in the tab, as an extra-small icon's.
const TAB_GLYPH: Rems = Rems(0.75);

/// What the scope switch's tab for them chooses for.
const TAB: &str = "Child sessions";

/// The tab's content: [`tab_label`], with the runtime as its glyph rather
/// than its name, which leaves the model more of the tab.
pub(super) fn tab_content(shown: &Shown) -> AnyElement {
    match shown.defaults.runtime() {
        Some(runtime) if runtime != Runtime::Rho => h_flex()
            .min_w_0()
            .gap(space::PART)
            .child(format!("{TAB} ·"))
            .child(glyph(runtime, TAB_GLYPH))
            .child(div().min_w_0().truncate().child(shown.model.clone()))
            .into_any_element(),
        _ => div()
            .min_w_0()
            .truncate()
            .child(tab_label(shown))
            .into_any_element(),
    }
}

/// `model` by its label among `offered`, else its id.
pub(super) fn model_name(model: &ModelRef, offered: &[ModelChoice]) -> SharedString {
    offered
        .iter()
        .find(|choice| choice.model() == model)
        .map_or_else(|| model.to_string(), |choice| choice.label().to_owned())
        .into()
}

/// The band under the list: the mode the sessions open in, with a warning
/// for a mode the daemon reports as unknown or a runtime that can't run
/// here, and a note while a change waits for the turn to end.
pub(super) fn render_band(
    shown: &Shown,
    applies: Applies,
    options: &SessionOptions,
    availability: Availability,
    settings: &WeakEntity<SessionSettings>,
    cx: &App,
) -> impl IntoElement {
    let theme = cx.theme();
    let started = &shown.defaults;
    v_flex()
        .border_t_1()
        .border_color(theme.border)
        .child(
            band()
                .child(
                    Label::new("Mode")
                        .text_xs()
                        .text_color(theme.muted_foreground),
                )
                .child(div().flex_1())
                .child(mode_menu(started, options, availability, settings)),
        )
        // The daemon says `unknown` for a saved choice it can't read, under
        // which it starts no session, and for a mode it or this client
        // doesn't know, under which sessions start; rho-ui can't tell which.
        .when(started.mode() == StartedMode::Unknown, |this| {
            this.child(note(
                "config-started-unreadable",
                "rho-ui can't read the saved mode. If sessions don't start, choose one.",
                theme.warning,
            ))
        })
        .when_some(shown.unavailable.clone(), |this, why| {
            this.child(note("config-started-unavailable", why, theme.warning))
        })
        .when(applies == Applies::WhenTurnEnds, |this| {
            this.child(note(
                "config-started-waiting",
                "Applies when the current turn ends.",
                theme.muted_foreground,
            ))
        })
}

/// Small text under the band's controls, in `color`.
fn note(id: &'static str, text: impl Into<SharedString>, color: Hsla) -> impl IntoElement {
    // A div, not a label row, so a long reason wraps in the panel.
    div()
        .id(id)
        .test_support()
        .px(space::SIBLING)
        .pb(space::SIBLING)
        .text_xs()
        .text_color(color)
        .child(text.into())
}

/// The button naming the mode the sessions this one starts open in, with a
/// menu of `Default` and the session's own modes. An unknown mode checks
/// none.
fn mode_menu(
    started: &StartedSessionDefaults,
    options: &SessionOptions,
    availability: Availability,
    settings: &WeakEntity<SessionSettings>,
) -> AnyElement {
    let label: SharedString = match started.mode() {
        StartedMode::Default => DEFAULT.into(),
        StartedMode::Chosen(mode) => mode.label().into(),
        StartedMode::Unknown => "Choose a mode".into(),
    };
    let modes = options
        .permission_mode()
        .map_or(&[][..], Choices::available);
    let entries = std::iter::once((SharedString::from(DEFAULT), None))
        .chain(
            modes
                .iter()
                .map(|&mode| (SharedString::from(mode.label()), Some(mode))),
        )
        .map(|(label, mode)| MenuChoice {
            checked: started.mode() == StartedMode::from(mode),
            change: Change::Started(StartedSessionChange::PermissionMode(mode)),
            label,
        })
        .collect();
    choice_menu(
        Button::new("config-started-mode")
            .ghost()
            .with_size(TOOL)
            .label(label),
        availability,
        Anchor::BottomRight,
        entries,
        settings,
    )
    .into_any_element()
}
