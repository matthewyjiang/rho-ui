//! How the hook dialog draws: its fields with what each lacks, which file
//! it saves to, the warning of a project whose hooks aren't trusted, why
//! the daemon refused, and its buttons.

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::alert::AlertVariant;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    dialog::DialogFooter,
    form::{field, h_form, Field},
    h_flex,
    input::Input,
    radio::{Radio, RadioGroup},
    select::Select,
    tab::{Tab, TabBar},
    v_flex, ActiveTheme as _, Disableable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, rems, Context, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    SharedString, Styled, Window,
};
use rho_ui_core::{takes_tools, HookDraft, HookProblem, HooksConfigScope, TimeUnit};

use super::{HookForm, LABEL_REMS};
use crate::design::space;
use crate::settings_view::configured::form::{alerted, lined, Lines};
use crate::settings_view::{exit, settle};

/// Which field a problem shows by.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Spot {
    Name,
    Tools,
    Command,
    Timeout,
    Env,
}

/// Where `problem` shows, and whether only once Save was tried: a field
/// left empty isn't wrong while the user is still filling the form in.
fn spot(problem: &HookProblem) -> (Spot, bool) {
    match problem {
        HookProblem::IdMissing => (Spot::Name, true),
        HookProblem::IdInvalid | HookProblem::IdTaken => (Spot::Name, false),
        HookProblem::ToolInvalid(_) => (Spot::Tools, false),
        HookProblem::CommandMissing => (Spot::Command, true),
        HookProblem::CommandUnsplit(_)
        | HookProblem::CommandBackslash
        | HookProblem::CommandNotByPath => (Spot::Command, false),
        HookProblem::TimeoutInvalid | HookProblem::TimeoutTooLong => (Spot::Timeout, false),
        HookProblem::VariableInvalid(_) => (Spot::Env, false),
    }
}

/// What `problem` of `draft`, going in the file at `path`, says to do.
fn said(problem: &HookProblem, draft: &HookDraft, path: &str) -> String {
    match problem {
        HookProblem::IdMissing => "Name it.".to_owned(),
        HookProblem::IdInvalid => "Letters, digits, -, _ and . only.".to_owned(),
        HookProblem::IdTaken => format!("{path} has a hook of this name. Pick another."),
        HookProblem::ToolInvalid(tool) => format!("{tool}: a * can only end a tool's name."),
        HookProblem::CommandMissing => "Type the command it runs.".to_owned(),
        HookProblem::CommandUnsplit(why) => format!("It doesn't split: {why}."),
        HookProblem::CommandBackslash => {
            "Quote a path with backslashes: \"C:\\Tools\\hook.exe\".".to_owned()
        }
        HookProblem::CommandNotByPath => {
            let program = draft.command.split_whitespace().next().unwrap_or_default();
            format!("A project's hook names its program by path: ./{program}, or an absolute path.")
        }
        HookProblem::TimeoutInvalid => "A whole number above zero.".to_owned(),
        HookProblem::TimeoutTooLong => "A hook runs for 10 minutes at most.".to_owned(),
        HookProblem::VariableInvalid(name) => {
            format!("{name}: list names only; it gets their values from Rho's environment.")
        }
    }
}

/// How a timeout's unit is named.
fn unit_label(unit: TimeUnit) -> &'static str {
    match unit {
        TimeUnit::Milliseconds => "ms",
        TimeUnit::Seconds => "seconds",
        TimeUnit::Minutes => "minutes",
    }
}

impl HookForm {
    /// What each field of `draft` lacks: those left empty only once Save
    /// was tried, and one line a field.
    fn lines(&self, draft: &HookDraft) -> Lines<Spot> {
        let path = &self.target.spot(&self.file).path;
        Lines::of(self.problems(draft), self.tried, spot, |problem| {
            said(problem, draft, path)
        })
    }

    /// When it runs, and on which tools.
    fn when(&self, lines: &Lines<Spot>, draft: &HookDraft) -> Vec<Field> {
        let saving = self.saves.is_busy();
        let event = Select::new(&self.events)
            .id("hooks-event")
            .accessibility_label("When")
            .placeholder("On another event")
            .search_placeholder("Find an event…")
            .disabled(saving);
        let mut fields = vec![field().label("When").child(event)];
        if takes_tools(draft.event) {
            let tools = field()
                .label("Tools")
                .child(Input::new(&self.tools).id("hooks-tools").disabled(saving));
            fields.push(lined(tools, lines.at(Spot::Tools), "hooks-tools-line"));
        }
        fields
    }

    /// What it runs, and for how long at most.
    fn runs(&self, lines: &Lines<Spot>, cx: &mut Context<'_, Self>) -> Vec<Field> {
        let saving = self.saves.is_busy();
        let command = field().label("Command").child(
            Input::new(&self.command)
                .id("hooks-command")
                .disabled(saving),
        );
        let command = lined(command, lines.at(Spot::Command), "hooks-command-line");
        let pick = cx.entity().downgrade();
        let unit = TabBar::new("hooks-unit")
            .segmented()
            .selected_index(
                TimeUnit::ALL
                    .iter()
                    .position(|unit| *unit == self.unit)
                    .unwrap_or_default(),
            )
            .children(TimeUnit::ALL.map(|unit| Tab::new().label(unit_label(unit)).disabled(saving)))
            .on_click(move |ix: &usize, _, cx| {
                let _ = pick.update(cx, |this, cx| this.set_unit(TimeUnit::ALL[*ix], cx));
            });
        let timeout = field().label("Timeout").child(
            h_flex()
                .flex_wrap()
                .gap(space::SIBLING)
                .child(
                    div().flex_none().w(rems(6.)).child(
                        Input::new(&self.timeout)
                            .id("hooks-timeout")
                            .disabled(saving),
                    ),
                )
                .child(unit),
        );
        let timeout = lined(timeout, lines.at(Spot::Timeout), "hooks-timeout-line");
        let env = field()
            .label("Variables")
            .child(Input::new(&self.env).id("hooks-env").disabled(saving));
        let env = lined(env, lines.at(Spot::Env), "hooks-env-line");
        vec![command, timeout, env]
    }

    /// Its name.
    fn name_field(&self, lines: &Lines<Spot>) -> Field {
        let saving = self.saves.is_busy();
        let name = field().label("Name").child(
            Input::new(&self.name)
                .id("hooks-name")
                .disabled(saving || self.is_placed()),
        );
        lined(name, lines.at(Spot::Name), "hooks-name-line")
    }

    /// The file it goes in, first: that decides how the command names its
    /// program, and whether the hook runs yet.
    fn file_field(&self, cx: &mut Context<'_, Self>) -> Field {
        let saving = self.saves.is_busy();
        if self.is_placed() {
            return field().label("File").child(
                div()
                    .text_sm()
                    .child(self.target.spot(&self.file).path.clone()),
            );
        }
        let user = &self.target.user;
        let project = self.target.project.as_ref().ok();
        let selected = usize::from(matches!(self.file, HooksConfigScope::Project { .. }));
        let view = cx.entity().downgrade();
        let project_label = match &self.target.project {
            Ok(spot) => format!("The project's, {}", spot.path),
            Err(why) => format!("The project's ({why})"),
        };
        let (user_file, project_file) = (user.file.clone(), project.map(|it| it.file.clone()));
        let files = RadioGroup::vertical("hooks-saves")
            .selected_index(Some(selected))
            .disabled(saving)
            .child(file_choice("user", format!("Yours, {}", user.path), None))
            .child(
                file_choice(
                    "project",
                    project_label,
                    project.is_none().then_some(cx.theme().muted_foreground),
                )
                .disabled(project.is_none()),
            )
            .on_click(move |ix: &usize, _, cx| {
                let file = match (*ix, &project_file) {
                    (1, Some(file)) => file.clone(),
                    _ => user_file.clone(),
                };
                let _ = view.update(cx, |this, cx| this.set_file(file, cx));
            });
        field().label("Saves to").items_start().child(files)
    }

    /// Cancel and Save.
    fn footer(&self, cx: &mut Context<'_, Self>) -> DialogFooter {
        let saving = self.saves.is_busy();
        let (cancel, submit) = (cx.entity().downgrade(), cx.entity().downgrade());
        let label = if self.base.is_new() {
            "Add hook"
        } else {
            "Save"
        };
        DialogFooter::new()
            .child(
                Button::new("hooks-cancel")
                    .outline()
                    .label("Cancel")
                    .on_click(move |_, window, cx| {
                        let _ = cancel.update(cx, |this, cx| exit::cancel(this, window, cx));
                    }),
            )
            .child(
                Button::new("hooks-save")
                    .primary()
                    .label(label)
                    .loading(saving)
                    .disabled(saving)
                    .on_click(move |_, window, cx| {
                        let _ = submit.update(cx, |this, cx| settle::save(this, window, cx));
                    }),
            )
    }
}

/// A file to save to, its `label` on more lines where one is too short: Kit's
/// own label asks for the room of its longest path instead.
fn file_choice(id: &'static str, label: String, color: Option<Hsla>) -> Radio {
    Radio::new(id).accessibility_label(label.clone()).child(
        div()
            .id(SharedString::from(format!("hooks-saves-{id}")))
            .test_support()
            .w_0()
            .min_w_full()
            .when_some(color, Styled::text_color)
            .child(label),
    )
}

impl Render for HookForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let draft = self.draft(cx);
        let lines = self.lines(&draft);
        let form = h_form()
            .label_width(window.rem_size() * LABEL_REMS)
            .child(self.file_field(cx))
            .children(self.base.is_new().then(|| self.name_field(&lines)));
        let execution = h_form()
            .label_width(window.rem_size() * LABEL_REMS)
            .children(self.when(&lines, &draft))
            .children(self.runs(&lines, cx));
        let place = &self.target.place;
        let trust = self.target.spot(&self.file).untrusted.then(|| {
            alerted(
                "hooks-form-untrusted",
                AlertVariant::Warning,
                Some("Not trusted yet"),
                format!("Rho on {place} skips this project's hooks."),
            )
        });
        v_flex()
            .id("hooks-form")
            .test_support()
            .gap_3()
            .child(form)
            .children(trust)
            .child(
                div()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .pt_3()
                    .child(execution),
            )
            .children(self.saves.alert("hooks-form-refused"))
            .child(self.footer(cx))
    }
}
