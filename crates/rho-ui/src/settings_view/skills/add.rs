//! Add skill…'s first dialog, which asks for the skill's name: its folder
//! and its `SKILL.md` both need it. Continue… opens the text to start from
//! ([`super::file`]).

use std::path::Path;

use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    dialog::{DialogEntrance, DialogFooter, DialogId},
    form::{field, v_form},
    input::{Input, InputEvent, InputState},
    v_flex, WindowExt as _,
};
use gpui_kit::{
    App, AppContext as _, Context, Entity, Focusable as _, IntoElement, ParentElement as _, Render,
    Styled as _, Subscription, Window,
};
use rho_ui_core::{SkillInfo, SkillSource};

use super::{file, place};
use crate::{
    configured::{Answer, Configured},
    confirm::open_dialog,
    machines::MachineId,
    settings_view::configured::{
        form::{lined, Tried},
        Spot,
    },
};

/// The dialog's width, in rems: the longest name there may be, 64 characters.
const WIDTH_REMS: f32 = 32.;

/// The most characters rho takes in a skill's name.
const NAME_MOST: usize = 64;

/// The dialog's content.
struct NewSkill {
    machine: MachineId,
    configured: Entity<Configured>,
    name: Entity<InputState>,
    /// The skills already there whose name a new one can't have, or would
    /// have in vain.
    taken: Vec<Taken>,
    tried: Tried,
    dialog: Option<DialogId>,
    _enter: Subscription,
}

/// A name that is taken, and by what.
struct Taken {
    name: String,
    why: String,
}

impl Taken {
    fn of(skill: &SkillInfo, home: Option<&Path>) -> Option<Self> {
        let why = match skill.source {
            SkillSource::User { .. } => {
                format!("{} has this name. Pick another.", place(skill, home))
            }
            SkillSource::BuiltIn => file::BUILT_IN.to_owned(),
            _ => return None,
        };
        Some(Self {
            name: skill.name.clone(),
            why,
        })
    }
}

/// Asks for a new skill's name on `spot`'s machine.
pub(super) fn open(
    configured: &Entity<Configured>,
    spot: &Spot,
    home: Option<&Path>,
    window: &mut Window,
    cx: &mut App,
) {
    let read = configured.read(cx).reading(&spot.machine);
    let taken = match read.map(|reading| &reading.skills) {
        Some(Answer::Listed(listed)) => listed
            .skills
            .iter()
            .filter_map(|skill| Taken::of(skill, home))
            .collect(),
        _ => Vec::new(),
    };
    let name = cx.new(|cx| InputState::new(window, cx));
    let view = cx.new(|cx| NewSkill {
        machine: spot.machine.clone(),
        configured: configured.clone(),
        name: name.clone(),
        taken,
        tried: Tried::Not,
        dialog: None,
        _enter: cx.subscribe_in(
            &name,
            window,
            |this: &mut NewSkill, _, event, window, cx| match event {
                InputEvent::PressEnter { .. } => this.go_on(window, cx),
                InputEvent::Change => cx.notify(),
                _ => {}
            },
        ),
    });
    let content = view.clone();
    let id = open_dialog(window, cx, move |dialog, window, _| {
        let content = content.clone();
        dialog
            .entrance(DialogEntrance::Fade)
            .title("Add skill")
            .w(window.rem_size() * WIDTH_REMS)
            .content(move |body, _, _| body.child(content.clone()))
    });
    view.update(cx, |this, _| this.dialog = Some(id));
    name.focus_handle(cx).focus(window, cx);
}

impl NewSkill {
    /// What is wrong with the name; one left empty, only once the user tried
    /// to go on.
    fn problem(&self, name: &str) -> Option<String> {
        if name.is_empty() {
            return (self.tried == Tried::Yes).then(|| "Name it.".to_owned());
        }
        let plain = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit();
        if !name
            .split('-')
            .all(|part| !part.is_empty() && part.chars().all(plain))
        {
            return Some("Lowercase letters, numbers and single hyphens only.".to_owned());
        }
        if name.len() > NAME_MOST {
            return Some(format!("{NAME_MOST} characters at most."));
        }
        // Names that differ only in case share a folder on some systems.
        let mut taken = self.taken.iter();
        let taken = taken.find(|taken| taken.name.eq_ignore_ascii_case(name))?;
        Some(taken.why.clone())
    }

    /// Opens the new skill's text in place of this dialog, once it has a
    /// name rho takes.
    fn go_on(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.tried = Tried::Yes;
        let name = self.name.read(cx).value().trim().to_owned();
        if self.problem(&name).is_some() {
            cx.notify();
            return;
        }
        self.close(window, cx);
        file::open_new(&self.machine, &name, &self.configured, window, cx);
    }

    fn close(&self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if let Some(dialog) = self.dialog {
            window.close_dialog_by_id(dialog, cx);
        }
    }
}

impl Render for NewSkill {
    fn render(&mut self, _: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let problem = self.problem(self.name.read(cx).value().trim());
        let name = field()
            .label("Name")
            .child(Input::new(&self.name).id("skill-name").aria_label("Name"));
        let name = match problem {
            Some(problem) => lined(name, Some(problem), "skill-name-line"),
            None => name.description("Other agents that use ~/.agents/skills get it too."),
        };
        v_flex().gap_3().child(v_form().child(name)).child(
            DialogFooter::new()
                .child(
                    Button::new("skill-name-cancel")
                        .outline()
                        .label("Cancel")
                        .on_click(cx.listener(|this, _, window, cx| this.close(window, cx))),
                )
                .child(
                    Button::new("skill-name-continue")
                        .primary()
                        .label("Continue…")
                        .on_click(cx.listener(|this, _, window, cx| this.go_on(window, cx))),
                ),
        )
    }
}
