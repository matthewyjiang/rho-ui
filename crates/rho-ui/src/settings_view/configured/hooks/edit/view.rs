//! How the hook dialog draws: its fields with what each lacks, which file
//! it saves to, the warning of a project whose hooks aren't trusted, why
//! the daemon refused, and its buttons.

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    alert::Alert,
    button::{Button, ButtonVariants as _},
    dialog::DialogFooter,
    form::{field, h_form, Field},
    h_flex,
    input::Input,
    menu::{DropdownMenu as _, PopupMenuItem},
    radio::{Radio, RadioGroup},
    v_flex, Disableable as _, Sizable as _,
};
use gpui_kit::{
    div, rems, Context, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    StatefulInteractiveElement as _, Styled as _, Window,
};
use rho_ui_core::{takes_tools, HookDraft, HookProblem, HooksConfigScope, TimeUnit};

use super::{HookForm, Phase, Trust, LABEL_REMS};
use crate::design::space;
use crate::settings_view::configured::form::{lined, refused, Lines};
use crate::settings_view::configured::hooks::{heading, EVENTS};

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

/// How a timeout's unit is named in its menu.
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
    fn when(&self, lines: &Lines<Spot>, cx: &mut Context<'_, Self>) -> Vec<Field> {
        let saving = matches!(self.phase, Phase::Saving);
        let pick = cx.entity().downgrade();
        let event = Button::new("hooks-event")
            .outline()
            .label(heading(self.event))
            .dropdown_caret(true)
            .disabled(saving)
            .dropdown_menu(move |menu, _, _| {
                EVENTS.iter().fold(menu, |menu, (event, heading)| {
                    let (pick, event) = (pick.clone(), *event);
                    menu.item(PopupMenuItem::new(*heading).on_click(move |_, _, cx| {
                        let _ = pick.update(cx, |this, cx| this.set_event(event, cx));
                    }))
                })
            });
        let mut fields = vec![field().label("When").child(event)];
        if takes_tools(self.event) {
            let tools = field()
                .label("Tools")
                .child(Input::new(&self.tools).id("hooks-tools").disabled(saving));
            let hint = "Separated by commas; leave it empty for every tool.";
            fields.push(lined(
                tools,
                lines.at(Spot::Tools),
                Some(hint),
                "hooks-tools-line",
            ));
        }
        fields
    }

    /// What it runs, and for how long at most.
    fn runs(&self, lines: &Lines<Spot>, cx: &mut Context<'_, Self>) -> Vec<Field> {
        let saving = matches!(self.phase, Phase::Saving);
        let command = field().label("Command").child(
            Input::new(&self.command)
                .id("hooks-command")
                .disabled(saving),
        );
        let hint = match self.file {
            HooksConfigScope::Project { .. } => {
                "From the project's folder; name the program by path."
            }
            HooksConfigScope::User => "Split into arguments as a shell would; no shell runs it.",
        };
        let command = lined(
            command,
            lines.at(Spot::Command),
            Some(hint),
            "hooks-command-line",
        );
        let pick = cx.entity().downgrade();
        let unit = Button::new("hooks-unit")
            .outline()
            .label(unit_label(self.unit))
            .dropdown_caret(true)
            .disabled(saving)
            .dropdown_menu(move |menu, _, _| {
                TimeUnit::ALL.into_iter().fold(menu, |menu, unit| {
                    let pick = pick.clone();
                    menu.item(
                        PopupMenuItem::new(unit_label(unit)).on_click(move |_, _, cx| {
                            let _ = pick.update(cx, |this, cx| this.set_unit(unit, cx));
                        }),
                    )
                })
            });
        let timeout = field().label("Timeout").child(
            h_flex()
                .gap(space::SIBLING)
                .child(
                    div().w(rems(6.)).child(
                        Input::new(&self.timeout)
                            .id("hooks-timeout")
                            .disabled(saving),
                    ),
                )
                .child(unit),
        );
        let timeout = lined(timeout, lines.at(Spot::Timeout), None, "hooks-timeout-line");
        let env = field()
            .label("Variables")
            .child(Input::new(&self.env).id("hooks-env").disabled(saving));
        let hint = "Names separated by commas, passed on from Rho's environment.";
        let env = lined(env, lines.at(Spot::Env), Some(hint), "hooks-env-line");
        vec![command, timeout, env]
    }

    /// Its name.
    fn name_field(&self, lines: &Lines<Spot>) -> Field {
        let saving = matches!(self.phase, Phase::Saving);
        let editing = !self.base.is_new();
        let name = field().label("Name").child(
            Input::new(&self.name)
                .id("hooks-name")
                .disabled(saving || editing),
        );
        let hint = if editing {
            "A hook keeps its name. To rename it, add it again."
        } else {
            "Tells it from the file's other hooks."
        };
        lined(name, lines.at(Spot::Name), Some(hint), "hooks-name-line")
    }

    /// The file it goes in, first: that decides how the command names its
    /// program, and whether the hook runs yet.
    fn file_field(&self, cx: &mut Context<'_, Self>) -> Field {
        let saving = matches!(self.phase, Phase::Saving);
        let editing = !self.base.is_new();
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
            .disabled(saving || editing)
            .child(Radio::new("user").label(format!("Yours, {}", user.path)))
            .child(
                Radio::new("project")
                    .label(project_label)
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
        let saving = matches!(self.phase, Phase::Saving);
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
                    .disabled(saving)
                    .on_click(move |_, window, cx| {
                        let _ = cancel.update(cx, |this, cx| this.cancel(window, cx));
                    }),
            )
            .child(
                Button::new("hooks-save")
                    .primary()
                    .label(label)
                    .loading(saving)
                    .disabled(saving)
                    .on_click(move |_, window, cx| {
                        let _ = submit.update(cx, |this, cx| this.submit(window, cx));
                    }),
            )
    }
}

impl Render for HookForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let draft = self.draft(cx);
        let lines = self.lines(&draft);
        let form = h_form()
            .label_width(window.rem_size() * LABEL_REMS)
            .child(self.file_field(cx))
            .children(self.when(&lines, cx))
            .children(self.runs(&lines, cx))
            .child(self.name_field(&lines));
        let place = &self.target.place;
        let trust = self.target.spot(&self.file).trust.as_ref().map(|trust| {
            let (alert, title) = match trust {
                Trust::Untrusted(hint) => (
                    Alert::warning(
                        "hooks-form-untrusted-alert",
                        format!(
                            "Rho on {place} doesn't run project hooks yet. It saves this one, and \
                             runs it once you {hint}"
                        ),
                    ),
                    "Not trusted yet",
                ),
                Trust::Unknown(hint) => (
                    Alert::info(
                        "hooks-form-untrusted-alert",
                        format!(
                            "Rho on {place} runs a project's hooks only once project hooks are \
                             trusted there. If they aren't, {hint}"
                        ),
                    ),
                    "Runs once trusted",
                ),
            };
            // Kit's Alert doesn't register for tests; its wrapper does.
            div()
                .id("hooks-form-untrusted")
                .test_support()
                .aria_label(title)
                .child(alert.title(title).small())
        });
        let refusal = match &self.phase {
            Phase::Editing(Some(why)) => Some(refused("hooks-form-refused", why)),
            _ => None,
        };
        v_flex()
            .id("hooks-form")
            .test_support()
            .gap_3()
            .child(form)
            .children(trust)
            .children(refusal)
            .child(self.footer(cx))
    }
}
