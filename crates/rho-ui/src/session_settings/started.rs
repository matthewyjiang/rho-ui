//! The panel's part for the sessions a session starts: the scope switch's
//! name for them, and the band under the list, with the reasoning level
//! and the mode they open in.
//! The list itself picks their model ([`super::model_list::Target::Started`]).
//! Each is `Default` until chosen.

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    label::Label,
    v_flex, ActiveTheme as _, Disableable as _, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, Anchor, AnyElement, App, ClickEvent, Context, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, SharedString, StatefulInteractiveElement as _, Styled as _,
    WeakEntity, Window,
};
use rho_ui_core::{
    ModelChoice, ModelRef, PermissionMode, ReasoningLevel, SessionId, StartedMode,
    StartedReasoning, StartedSessionChange, StartedSessionDefaults, StartedSessionsSource,
};

use super::install_notice::InstallRow;
use super::model_list::{lane, ROW_INSET};
use super::panel::{reasoning_id, reasoning_row, LevelChoice, LevelRow, Panel};
use super::{choice_menu, Availability, Change, MenuChoice, SessionSettings, SettingsEvent};
use crate::design::{space, CHROME};

/// The first entry of the mode menu, and the mode's name while none is
/// chosen: the sessions take the config's.
const DEFAULT: &str = "Default";

/// When a change to the choice applies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Applies {
    /// A daemon with live inheritance, including while a turn runs.
    NewChildren,
    /// No change is on its way or the turn has ended.
    Now,
    /// When the session's turn under way ends: the sessions the turn starts
    /// until then open with the choice as it was.
    WhenTurnEnds,
}

/// What the sessions a session starts open with, as the panel names it.
pub(super) struct Shown {
    pub(super) source: Option<Source>,
    pub(super) awaiting_override: bool,
    pub(super) defaults: StartedSessionDefaults,
    /// Why their runtime can't run on the session's machine, in the
    /// daemon's words: each of them fails to start.
    pub(super) unavailable: Option<SharedString>,
    /// What makes their runtime run, where the daemon can install it.
    pub(super) install: Option<InstallRow>,
    /// The levels their model takes, which they can be chosen to reason
    /// at; `None` where no level can be chosen for them.
    pub(super) levels: Option<Vec<ReasoningLevel>>,
    /// The modes they can be chosen to open in.
    pub(super) modes: Vec<PermissionMode>,
    /// Auto is chosen, and rho has no classifier model to run it with: each
    /// of them fails to start.
    pub(super) needs_classifier: bool,
}

/// A source the sidebar can't name is not a link.
#[derive(Clone, PartialEq, Eq)]
pub(super) enum Source {
    Inherited {
        session: SessionId,
        title: Option<SharedString>,
    },
    Overridden,
}

impl SessionSettings {
    pub(crate) fn sync_source(
        &mut self,
        source: Option<&StartedSessionsSource>,
        title: Option<SharedString>,
        cx: &mut Context<'_, Self>,
    ) {
        let source = source.map(|source| {
            if source.overridden {
                Source::Overridden
            } else {
                Source::Inherited {
                    session: source.session.clone(),
                    title,
                }
            }
        });
        if self.started_source != source {
            self.started_source = source;
            cx.notify();
        }
    }

    pub(super) fn shown_source(&self) -> Option<Source> {
        if !self.daemon.info().inherits_started_sessions() {
            return None;
        }
        let source = self.started_source.as_ref()?;
        Some(if self.changes.overriding() {
            Source::Overridden
        } else {
            source.clone()
        })
    }
}

/// The source governs the model list and both controls below it.
pub(super) fn source_row(
    shown: &Shown,
    availability: Availability,
    settings: &WeakEntity<SessionSettings>,
    cx: &App,
) -> Option<impl IntoElement> {
    let muted = cx.theme().muted_foreground;
    let label = |text: &'static str| Label::new(text).text_xs().text_color(muted);
    let row = h_flex().h_6().gap(space::PART);
    let settings = settings.clone();
    let row = match shown.source.clone()? {
        Source::Overridden => row.justify_between().child(label("Overridden")).child(
            Button::new("config-started-inherit")
                .ghost()
                .xsmall()
                .text_color(muted)
                .flex_shrink_0()
                .label("Remove override")
                .disabled(availability == Availability::Disabled || shown.awaiting_override)
                .on_click(move |_, window, cx| {
                    let _ =
                        settings.update(cx, |this, cx| this.request(Change::Inherit, window, cx));
                }),
        ),
        Source::Inherited {
            session,
            title: Some(title),
        } => row.child(label("Inherited from").flex_shrink_0()).child(
            Button::new("config-started-source")
                .link()
                .small()
                .flex_shrink_1()
                .min_w_0()
                .label(title)
                .on_click(move |_, _, cx| {
                    let _ = settings.update(cx, |this, cx| {
                        this.close_panel(cx);
                        cx.emit(SettingsEvent::OpenSource(session.clone()));
                    });
                }),
        ),
        Source::Inherited { title: None, .. } => {
            row.child(label("Inherited from another session").truncate())
        }
    };
    Some(
        h_flex()
            .pl(ROW_INSET)
            .pr(space::PART)
            .pt(space::SIBLING)
            .pb(space::PART)
            .child(lane(None, row)),
    )
}

/// The scope switch's name for them.
pub(super) const TAB: &str = "Child sessions";

/// `model` by its label among `offered`, else its id.
pub(super) fn model_name(model: &ModelRef, offered: &[ModelChoice]) -> SharedString {
    offered
        .iter()
        .find(|choice| choice.model() == model)
        .map_or_else(|| model.to_string(), |choice| choice.label().to_owned())
        .into()
}

/// The band under the list: the reasoning level and the mode the sessions
/// open in, with a warning for a mode the daemon reports as unknown, for
/// Auto without a classifier model, or for a runtime that can't run here,
/// and a note while a change waits for the turn to end. The levels sit as
/// the session's own do, in `width`.
pub(super) fn render_band(
    shown: &Shown,
    panel: &Panel,
    settings: &WeakEntity<SessionSettings>,
    width: Pixels,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement {
    let Panel {
        applies,
        availability,
        ..
    } = *panel;
    let started = &shown.defaults;
    let levels = shown.levels.as_ref().map(|levels| {
        let row = level_row(started.reasoning(), levels, availability);
        let room = width - (space::PART * 2.).to_pixels(window.rem_size());
        h_flex()
            .p(space::PART)
            .child(reasoning_row(row, settings, room, window, cx))
    });
    let theme = cx.theme();
    v_flex()
        .border_t_1()
        .border_color(theme.border)
        .children(levels)
        .child(band(
            "Permission mode",
            mode_menu(started, &shown.modes, availability, settings),
            cx,
        ))
        // The daemon says `unknown` for a saved choice it can't read, under
        // which it starts no session, and for a mode it or this client
        // doesn't know, under which sessions start; rho-ui can't tell which.
        .when(started.mode() == StartedMode::Unknown, |this| {
            this.child(note(
                "config-started-unreadable",
                "Rho UI can't read the saved mode. If sessions don't start, choose one.",
                theme.warning,
            ))
        })
        .when(shown.needs_classifier, |this| {
            this.child(note(
                "config-started-needs-classifier",
                "Sessions won't start in Auto until you choose a permission classifier model in Settings → Agents → Behavior.",
                theme.warning,
            ))
        })
        .when_some(shown.unavailable.clone(), |this, why| {
            this.child(note("config-started-unavailable", why, theme.warning))
        })
        .children(shown.install.as_ref().map(|row| {
            let runtime = row.offer.runtime;
            let settings = settings.clone();
            let install = move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                let _ = settings.update(cx, |settings, cx| settings.install(runtime, cx));
            };
            div()
                .px(space::SIBLING)
                .pb(space::SIBLING)
                .child(row.render(install, cx))
        }))
        .when(applies == Applies::NewChildren, |this| {
            let text = "Applies to new child sessions";
            this.child(h_flex().px(ROW_INSET).pb(space::SIBLING)
                .id("config-started-applies").test_support().aria_label(text)
                .child(lane(None, Label::new(text).text_xs().text_color(theme.muted_foreground))))
        })
        .when(applies == Applies::WhenTurnEnds, |this| {
            this.child(note(
                "config-started-waiting",
                "Applies when the current turn ends.",
                theme.muted_foreground,
            ))
        })
}

/// A band of controls under the list: `label` on the rows' text lane, and
/// `controls` at its far end, on one centre line.
pub(super) fn band(
    label: impl Into<SharedString>,
    controls: impl IntoElement,
    cx: &App,
) -> impl IntoElement {
    h_flex()
        .py(space::PART)
        .pl(ROW_INSET)
        .pr(space::PART)
        .child(lane(
            None,
            h_flex()
                .gap(space::SIBLING)
                .child(
                    Label::new(label.into())
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .flex_1()
                        .truncate(),
                )
                .child(controls),
        ))
}

/// The sessions' level as a [`LevelRow`]: `Default`, then `levels`. A
/// level chosen that their model doesn't take checks the one they run
/// at, the nearest it takes; a level the daemon reports that this client
/// can't name checks none.
fn level_row(
    chosen: StartedReasoning,
    levels: &[ReasoningLevel],
    availability: Availability,
) -> LevelRow<StartedReasoning> {
    let current = match chosen {
        StartedReasoning::Chosen(level) => level
            .nearest_in(levels)
            .map_or(chosen, StartedReasoning::Chosen),
        StartedReasoning::Default | StartedReasoning::Unknown => chosen,
    };
    let default = LevelChoice {
        label: DEFAULT,
        id: "default",
        value: StartedReasoning::Default,
        change: Change::Started(StartedSessionChange::Reasoning(None)),
    };
    let levels = levels.iter().map(|&level| LevelChoice {
        label: level.label(),
        id: reasoning_id(level),
        value: StartedReasoning::Chosen(level),
        change: Change::Started(StartedSessionChange::Reasoning(Some(level))),
    });
    LevelRow {
        id: "config-started-reasoning",
        current,
        choices: std::iter::once(default).chain(levels).collect(),
        availability,
    }
}

/// Small text under the band's controls, in `color`.
pub(super) fn note(
    id: &'static str,
    text: impl Into<SharedString>,
    color: Hsla,
) -> impl IntoElement {
    // A div, not a label row, so a long reason wraps in the panel.
    let text = text.into();
    div()
        .id(id)
        .test_support()
        .aria_label(text.clone())
        .px(space::SIBLING)
        .pb(space::SIBLING)
        .text_xs()
        .text_color(color)
        .child(text)
}

/// The button naming the mode the sessions this one starts open in, with a
/// menu of `Default` and `modes`. An unknown mode checks none, and so does
/// one that isn't among them.
fn mode_menu(
    started: &StartedSessionDefaults,
    modes: &[PermissionMode],
    availability: Availability,
    settings: &WeakEntity<SessionSettings>,
) -> AnyElement {
    let label: SharedString = match started.mode() {
        StartedMode::Default => DEFAULT.into(),
        StartedMode::Chosen(mode) => mode.label().into(),
        StartedMode::Unknown => "Choose a mode".into(),
    };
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
            .with_size(CHROME)
            .label(label)
            .dropdown_caret(true),
        availability,
        Anchor::BottomRight,
        entries,
        settings,
    )
    .into_any_element()
}
