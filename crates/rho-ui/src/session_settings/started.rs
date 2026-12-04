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
    SharedString, Styled as _, WeakEntity,
};
use rho_ui_core::{
    Choices, ModelChoice, ModelRef, SessionOptions, StartedMode, StartedSessionChange,
    StartedSessionDefaults,
};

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

/// The scope switch's label: what it chooses for, and the model the
/// sessions open on.
pub(super) fn tab_label(started: &StartedSessionDefaults, offered: &[ModelChoice]) -> SharedString {
    let model = started.model().map_or_else(
        || SharedString::from(DEFAULT),
        |model| model_name(model, offered),
    );
    format!("Sessions it starts · {model}").into()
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
/// for a mode the daemon reports as unknown, and a note while a change
/// waits for the turn to end.
pub(super) fn render_band(
    started: &StartedSessionDefaults,
    applies: Applies,
    options: &SessionOptions,
    availability: Availability,
    settings: &WeakEntity<SessionSettings>,
    cx: &App,
) -> impl IntoElement {
    let theme = cx.theme();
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
        .when(applies == Applies::WhenTurnEnds, |this| {
            this.child(note(
                "config-started-waiting",
                "Applies when the current turn ends.",
                theme.muted_foreground,
            ))
        })
}

/// One line of small text under the band's controls, in `color`.
fn note(id: &'static str, text: &'static str, color: Hsla) -> impl IntoElement {
    h_flex()
        .id(id)
        .test_support()
        .px(space::SIBLING)
        .pb(space::SIBLING)
        .child(Label::new(text).text_xs().text_color(color))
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
