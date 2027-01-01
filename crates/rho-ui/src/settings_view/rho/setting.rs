//! One setting of the Rho page, of all machines or of one: its value, where
//! a change to it goes ([`SettingRef`]), what its box holds, and what typing
//! there does ([`typed_change`]).

use std::{cell::Cell, rc::Rc};

use gpui_kit::component::{
    input::InputState,
    setting::{RenderOptions, SelectIndex},
    ElementExt as _,
};
use gpui_kit::{
    App, Div, Entity, Focusable as _, Pixels, SharedString, Styled as _, Subscription, Window,
};
use rho_ui_core::{
    agent_settings::{no_cap, SettingChange, SettingKey, SettingKind, SettingSpec, SettingValue},
    AgentSettings,
};

use super::shared_rows;
use crate::{
    in_view::RING_ROOM,
    machines::MachineId,
    rho_settings::{Loaded, Problem, RhoSettings, Tried},
    settings_view::dialog_size,
    shared_changes::{Scope, SharedChanges},
};

/// The text box of one text or number setting.
pub(super) struct SettingInput {
    /// Whose setting, and which.
    pub(super) at: (Scope, SettingKey),
    pub(super) state: Entity<InputState>,
    /// What the page last put in it: anything else was typed.
    pub(super) shown: SharedString,
    /// What it says while it is empty.
    pub(super) empty: &'static str,
    /// The last number it showed, which a setting with no cap goes back to:
    /// a new box, as for a machine picked again, starts from the default.
    pub(super) number: Option<u64>,
    pub(super) drawn: LastDrawn,
    pub(super) _subscription: Subscription,
}

/// Where a box was last drawn, once it was.
#[derive(Clone, Default)]
pub(super) struct LastDrawn(Rc<Cell<Option<Drawn>>>);

#[derive(Clone, Copy)]
struct Drawn {
    group: SelectIndex,
    /// How far above the page's end the box ended.
    room: Pixels,
    /// How high the dialog was, whose end the page's follows.
    dialog: Pixels,
}

impl LastDrawn {
    /// Draws `field`, the box of `state` in the group `options` are for.
    pub(super) fn watch(
        &self,
        state: &Entity<InputState>,
        field: Div,
        options: &RenderOptions,
    ) -> Div {
        let (last, state) = (self.clone(), state.clone());
        let group = SelectIndex {
            page_ix: options.page_ix(),
            group_ix: Some(options.group_ix()),
        };
        field.relative().on_prepaint(move |bounds, window, cx| {
            // Kit's input asks for this too, but in the browser a frame
            // early, before the canvas has the window's new size.
            if state.focus_handle(cx).is_focused(window) && last.cut_off(window, cx).is_some() {
                window.request_autoscroll(bounds.dilate(RING_ROOM));
            }
            last.0.set(Some(Drawn {
                group,
                room: window.content_mask().bounds.bottom() - bounds.bottom(),
                dialog: dialog_size(window, cx).height,
            }));
        })
    }

    /// The group to scroll to for the box to stay in view, if the dialog has
    /// since become too low for where it was.
    pub(super) fn cut_off(&self, window: &Window, cx: &App) -> Option<SelectIndex> {
        let drawn = self.0.get()?;
        let lost = drawn.dialog - dialog_size(window, cx).height;
        (lost > Pixels::ZERO && lost > drawn.room).then_some(drawn.group)
    }
}

impl SettingInput {
    pub(super) fn is_typed_in(&self, cx: &App) -> bool {
        self.state.read(cx).value() != self.shown
    }

    /// Puts what its setting holds in the box.
    pub(super) fn show(&mut self, saved: BoxText, window: &mut Window, cx: &mut App) {
        let text = match self.number {
            Some(number) if saved.no_cap => number.to_string().into(),
            _ => saved.text,
        };
        self.number = text.parse().ok().or(self.number);
        if self.state.read(cx).value() != text {
            let text = text.clone();
            self.state
                .update(cx, |state, cx| state.set_value(text, window, cx));
        }
        self.shown = text;
    }
}

/// What the box of one text or number setting shows.
pub(super) struct BoxText {
    pub(super) at: (Scope, SettingKey),
    pub(super) kind: TextKind,
    /// The setting's value, or what the user typed that didn't save. With no
    /// cap, the default number, for a box that has shown none.
    pub(super) text: SharedString,
    /// Whether it is a number setting with no cap, whose box is off.
    pub(super) no_cap: bool,
    /// What the box says while it is empty.
    pub(super) empty: &'static str,
}

/// What a text box holds.
#[derive(Clone, Copy)]
pub(super) enum TextKind {
    Integer { min: u64, max: Option<u64> },
    Text,
}

/// One setting of all machines or of one, for its control's closures.
#[derive(Clone)]
pub(super) struct SettingRef {
    pub(super) settings: Entity<RhoSettings>,
    pub(super) shared: Entity<SharedChanges>,
    pub(super) scope: Scope,
    pub(super) key: SettingKey,
}

/// Where a change to a setting goes.
enum Goes<'a> {
    /// To one machine's `config.toml`.
    Alone(&'a MachineId),
    /// To the machines that sync.
    Shared(&'a Scope),
}

/// The settings of `scope`, once they are read.
pub(super) fn settings_of<'a>(
    scope: &Scope,
    shared: &'a SharedChanges,
    settings: &'a RhoSettings,
) -> Option<&'a AgentSettings> {
    let own = || -> Option<&'a AgentSettings> {
        match scope {
            Scope::One(machine) => match settings.loaded(machine)? {
                Loaded::Ready(settings) => Some(settings),
                Loaded::Reading | Loaded::Failed(_) => None,
            },
            Scope::All => None,
        }
    };
    shared.settings(scope).or_else(own)
}

impl SettingRef {
    /// Where its changes go. A setting machines keep the same goes through
    /// [`SharedChanges`]; any other is one machine's alone.
    fn goes(&self, cx: &App) -> Goes<'_> {
        match &self.scope {
            Scope::One(machine) if !self.shared.read(cx).holds(&self.scope, &self.key) => {
                Goes::Alone(machine)
            }
            scope => Goes::Shared(scope),
        }
    }

    pub(super) fn is_shared(&self, cx: &App) -> bool {
        matches!(self.goes(cx), Goes::Shared(_))
    }

    /// Whether it is that of all machines, which have no one value for it.
    pub(super) fn lacks_one_value(&self, cx: &App) -> bool {
        self.shared.read(cx).lacks_one_value(&self.scope, &self.key)
    }

    /// The settings it is one of, once they are read.
    pub(super) fn agent_settings<'a>(&self, cx: &'a App) -> Option<&'a AgentSettings> {
        settings_of(&self.scope, self.shared.read(cx), self.settings.read(cx))
    }

    /// Reads its settings, unless it has no one value in them.
    fn read<R>(&self, cx: &App, read: impl FnOnce(&AgentSettings) -> R) -> Option<R> {
        if self.lacks_one_value(cx) {
            return None;
        }
        self.agent_settings(cx).map(read)
    }

    pub(super) fn value(&self, cx: &App) -> Option<SettingValue> {
        self.read(cx, |settings| settings.value(&self.key).cloned())
            .flatten()
    }

    pub(super) fn has_no_cap(&self, cx: &App) -> bool {
        self.read(cx, |settings| settings.has_no_cap(&self.key))
            .unwrap_or_default()
    }

    pub(super) fn is_set(&self, cx: &App) -> bool {
        self.read(cx, |settings| settings.is_set(&self.key))
            .unwrap_or_default()
    }

    pub(super) fn set(&self, value: SettingValue, cx: &mut App) {
        let key = self.key.clone();
        // Auto and its classifier are one policy in Rho. Older machines
        // without the classifier setting can still accept Auto on its own.
        if key.as_str() == "behavior.permission_mode"
            && matches!(&value,SettingValue::Text(mode) if mode=="auto")
        {
            let classifier = Self {
                key: SettingKey::new("internal_agents.permission-classifier"),
                ..self.clone()
            };
            if classifier.read(cx, |settings| {
                settings.spec(&classifier.key).is_some()
                    && settings.value(&classifier.key).is_none()
            }) == Some(true)
            {
                classifier.set_problem(
                    "Choose a model here first.".into(),
                    Tried::Change(SettingChange::Set { key, value }),
                    cx,
                );
                return;
            }
        }
        self.change(SettingChange::Set { key, value }, cx);
    }

    /// What puts it back to its default, over what is on screen now.
    pub(super) fn reset(&self, cx: &App) -> impl FnOnce(&mut App) + 'static {
        let key = self.key.clone();
        let change = SettingChange::Reset { key };
        let work = match self.goes(cx) {
            Goes::Alone(_) => None,
            Goes::Shared(scope) => Some(self.shared.read(cx).changing(scope, change.clone())),
        };
        let setting = self.clone();
        move |cx| match work {
            Some(work) => setting
                .shared
                .update(cx, |shared, cx| shared.send(work, cx)),
            None => {
                setting.change(change, cx);
            }
        }
    }

    /// Makes `change`. Returns whether it was made, not asked about first.
    pub(super) fn change(&self, change: SettingChange, cx: &mut App) -> bool {
        match self.goes(cx) {
            Goes::Alone(machine) => {
                self.settings
                    .update(cx, |settings, cx| settings.change(machine, change, cx));
                true
            }
            Goes::Shared(scope) => self
                .shared
                .update(cx, |shared, cx| shared.change(scope, change, cx)),
        }
    }

    /// The user's last change to it, if that didn't land as made.
    pub(super) fn problem<'a>(&self, cx: &'a App) -> Option<&'a Problem> {
        match self.goes(cx) {
            Goes::Alone(machine) => self.settings.read(cx).problems().get(machine, &self.key),
            Goes::Shared(scope) => self.shared.read(cx).problems().get(scope, &self.key),
        }
    }

    /// Says `why` what the user `tried` didn't land as made.
    pub(super) fn set_problem(&self, why: SharedString, tried: Tried, cx: &mut App) {
        let key = self.key.clone();
        let problem = Problem { key, why, tried };
        match self.goes(cx) {
            Goes::Alone(machine) => self.settings.update(cx, |settings, cx| {
                settings.set_problem(machine, problem, cx);
            }),
            Goes::Shared(scope) => self
                .shared
                .update(cx, |shared, cx| shared.set_problem(scope, problem, cx)),
        }
    }

    /// Gives up on what was typed in its box but isn't saved, and returns
    /// what the box shows then.
    pub(super) fn give_up(&self, cx: &mut App) -> SharedString {
        match self.goes(cx) {
            Goes::Alone(machine) => self.settings.update(cx, |settings, cx| {
                settings.give_up(machine, &self.key, cx);
            }),
            Goes::Shared(scope) => self
                .shared
                .update(cx, |shared, cx| shared.give_up(scope, &self.key, cx)),
        }
        value_text(self.value(cx).as_ref())
    }

    /// What its box shows, for a text or number setting `spec`.
    pub(super) fn box_text(&self, spec: &SettingSpec, cx: &App) -> Option<BoxText> {
        let kind = match &spec.kind {
            SettingKind::Integer { min, max, .. } => TextKind::Integer {
                min: *min,
                max: *max,
            },
            SettingKind::Text => TextKind::Text,
            _ => return None,
        };
        let settings = self.agent_settings(cx)?;
        let uncapped = self.has_no_cap(cx);
        let text = match (kind, &spec.default) {
            (TextKind::Integer { .. }, Some(SettingValue::Integer(number))) if uncapped => {
                number.to_string().into()
            }
            (TextKind::Integer { min, .. }, _) if uncapped => min.to_string().into(),
            _ => self
                .problem(cx)
                // Turning the cap off isn't typed in the box.
                .filter(|problem| {
                    let off = SettingChange::Set {
                        key: spec.key.clone(),
                        value: no_cap(),
                    };
                    !settings.takes_no_cap(&spec.key) || problem.unsaved() != Some(&off)
                })
                .and_then(Problem::typed)
                .unwrap_or_else(|| value_text(self.value(cx).as_ref())),
        };
        Some(BoxText {
            at: (self.scope.clone(), self.key.clone()),
            kind,
            text,
            no_cap: uncapped,
            empty: self.unset(cx),
        })
    }

    /// What its control says while it has no value to show.
    pub(super) fn unset(&self, cx: &App) -> &'static str {
        if self.lacks_one_value(cx) {
            return shared_rows::SEPARATE;
        }
        let settings = self.agent_settings(cx);
        let automatic = settings.filter(|settings| settings.can_be_automatic(&self.key));
        automatic.map_or("", |settings| settings.unset_text(&self.key))
    }
}

/// What a text or number setting's box shows for `value`.
pub(super) fn value_text(value: Option<&SettingValue>) -> SharedString {
    match value {
        Some(SettingValue::Integer(number)) => number.to_string().into(),
        Some(SettingValue::Text(text)) => text.clone().into(),
        _ => SharedString::default(),
    }
}

/// What typing in a setting's box does.
pub(super) enum Typed {
    /// The setting takes it: the change that makes, if any, and for a
    /// number clamped to the setting's bounds, what it became and why.
    Takes {
        change: Option<SettingChange>,
        clamped: Option<(SettingValue, String)>,
    },
    /// The setting doesn't take it, and why.
    Refused(String),
}

/// What typing `text` in `setting`'s box does; `None` while its settings
/// aren't read. Empty resets the setting. A change that didn't save is made
/// again though the settings may still show it.
pub(super) fn typed_change(setting: &SettingRef, text: &str, cx: &App) -> Option<Typed> {
    let takes = |change| {
        Some(Typed::Takes {
            change,
            clamped: None,
        })
    };
    let key = &setting.key;
    let settings = setting.agent_settings(cx)?;
    let unsaved = setting.problem(cx).and_then(Problem::unsaved);
    let Some(spec) = settings.spec(key) else {
        return takes(None);
    };
    // Its box is off, but may still have the keyboard.
    if setting.has_no_cap(cx) {
        return takes(None);
    }
    if text.is_empty() {
        let reset = SettingChange::Reset { key: key.clone() };
        return takes((setting.is_set(cx) || unsaved == Some(&reset)).then_some(reset));
    }
    let (value, clamped) = match &spec.kind {
        SettingKind::Integer { min, max, .. } => {
            let bounds = match max {
                Some(max) => format!("from {min} to {max}"),
                None => format!("of at least {min}"),
            };
            // Signed, as a negative number is clamped to the bounds too.
            let Ok(number) = text.parse::<i128>() else {
                return Some(Typed::Refused(format!(
                    "Not saved: takes a whole number {bounds}."
                )));
            };
            let bounded = number
                .max((*min).into())
                .min(max.unwrap_or(u64::MAX).into());
            let kept = u64::try_from(bounded).unwrap_or(*min);
            let clamped = (bounded != number).then(|| {
                let why = format!("Takes a number {bounds}, so {number} became {kept}.");
                (SettingValue::Integer(kept), why)
            });
            (SettingValue::Integer(kept), clamped)
        }
        SettingKind::Text => (SettingValue::Text(text.to_owned()), None),
        _ => return takes(None),
    };
    let held = setting.value(cx).as_ref() == Some(&value);
    let key = key.clone();
    let set = SettingChange::Set { key, value };
    Some(Typed::Takes {
        change: (!held || unsaved == Some(&set)).then_some(set),
        clamped,
    })
}
