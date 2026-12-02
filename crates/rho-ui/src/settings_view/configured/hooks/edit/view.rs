//! How the hook dialog draws: its fields with what each lacks, which file
//! it saves to, the warning of a project whose hooks aren't trusted, why
//! the daemon refused, and its buttons.

use gpui_kit::assets::IconName as Lucide;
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
    v_flex, ActiveTheme as _, Disableable as _, Icon, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, rems, AnyElement, App, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, SharedString, StatefulInteractiveElement as _, Styled as _, Window,
};
use rho_ui_core::{takes_tools, HookDraft, HookFile, HookProblem, HookSave, TimeUnit};

use super::{HookForm, Phase, LABEL_REMS};
use crate::design::space;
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
        HookProblem::CommandUnsplit(_) | HookProblem::CommandNotByPath => (Spot::Command, false),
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

/// A field's line: what it lacks, in the danger color, else `hint`.
fn line(
    problem: Option<String>,
    hint: Option<String>,
    id: &'static str,
) -> Option<impl Fn(&mut Window, &mut App) -> AnyElement> {
    let (text, bad): (SharedString, bool) = match (problem, hint) {
        (Some(problem), _) => (problem.into(), true),
        (None, Some(hint)) => (hint.into(), false),
        (None, None) => return None,
    };
    Some(move |_: &mut Window, cx: &mut App| {
        let theme = cx.theme();
        h_flex()
            .id(id)
            .test_support()
            .aria_label(text.clone())
            .gap(space::PART)
            .text_xs()
            .text_color(if bad {
                theme.danger
            } else {
                theme.muted_foreground
            })
            .when(bad, |this| {
                this.child(Icon::new(Lucide::CircleAlert).xsmall())
            })
            .child(text.clone())
            .into_any_element()
    })
}

/// `field`, described by `line` when there is one.
fn lined(
    field: Field,
    line: Option<impl Fn(&mut Window, &mut App) -> AnyElement + 'static>,
) -> Field {
    match line {
        Some(line) => field.description_fn(line),
        None => field,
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

/// What each field lacks, once it should say so.
struct Lines(Vec<(Spot, String)>);

impl Lines {
    fn at(&self, at: Spot) -> Option<String> {
        self.0
            .iter()
            .find(|(it, _)| *it == at)
            .map(|(_, text)| text.clone())
    }
}

impl HookForm {
    /// What each field of `draft` lacks: those left empty only once Save
    /// was tried, and one line a field.
    fn lines(&self, draft: &HookDraft) -> Lines {
        let path = &self.target.spot(&self.file).path;
        let mut lines: Vec<(Spot, String)> = Vec::new();
        for problem in self.problems(draft) {
            let (at, when_tried) = spot(&problem);
            if (self.tried || !when_tried) && !lines.iter().any(|(it, _)| *it == at) {
                lines.push((at, said(&problem, draft, path)));
            }
        }
        Lines(lines)
    }

    /// When it runs, and on which tools.
    fn when(&self, lines: &Lines, cx: &mut Context<'_, Self>) -> Vec<Field> {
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
            let hint = "Separated by commas; leave it empty for every tool.".to_owned();
            fields.push(lined(
                tools,
                line(lines.at(Spot::Tools), Some(hint), "hooks-tools-line"),
            ));
        }
        fields
    }

    /// What it runs, and for how long at most.
    fn runs(&self, lines: &Lines, cx: &mut Context<'_, Self>) -> Vec<Field> {
        let saving = matches!(self.phase, Phase::Saving);
        let command = field().label("Command").child(
            Input::new(&self.command)
                .id("hooks-command")
                .disabled(saving),
        );
        let hint = match self.file {
            HookFile::Project(_) => "From the project's folder; name the program by path.",
            HookFile::User => "Split into arguments as a shell would; no shell runs it.",
        };
        let command = lined(
            command,
            line(
                lines.at(Spot::Command),
                Some(hint.to_owned()),
                "hooks-command-line",
            ),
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
        let timeout = lined(
            timeout,
            line(lines.at(Spot::Timeout), None, "hooks-timeout-line"),
        );
        let env = field()
            .label("Variables")
            .child(Input::new(&self.env).id("hooks-env").disabled(saving));
        let hint = "Names separated by commas, passed on from Rho's environment.".to_owned();
        let env = lined(env, line(lines.at(Spot::Env), Some(hint), "hooks-env-line"));
        vec![command, timeout, env]
    }

    /// Its name.
    fn name_field(&self, lines: &Lines) -> Field {
        let saving = matches!(self.phase, Phase::Saving);
        let editing = self.save == HookSave::Edit;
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
        lined(
            name,
            line(
                lines.at(Spot::Name),
                Some(hint.to_owned()),
                "hooks-name-line",
            ),
        )
    }

    /// The file it goes in, first: that decides how the command names its
    /// program, and whether the hook runs yet.
    fn file_field(&self, cx: &mut Context<'_, Self>) -> Field {
        let saving = matches!(self.phase, Phase::Saving);
        let editing = self.save == HookSave::Edit;
        let user = &self.target.user;
        let project = self.target.project.as_ref();
        let selected = usize::from(matches!(self.file, HookFile::Project(_)));
        let view = cx.entity().downgrade();
        let project_label = project.map_or_else(
            || "The project's (pick a project above)".to_owned(),
            |spot| format!("The project's, {}", spot.path),
        );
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
        let label = match self.save {
            HookSave::Edit => "Save",
            HookSave::Add => "Add hook",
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
        let untrusted = match &self.file {
            HookFile::Project(_) => self.target.spot(&self.file).untrusted.clone(),
            HookFile::User => None,
        };
        let untrusted = untrusted.map(|hint| {
            let text = format!(
                "Rho on {} doesn't run project hooks yet. It saves this one, and runs it once \
                 you {hint}",
                self.target.place
            );
            // Kit's Alert doesn't register for tests; its wrapper does.
            div().id("hooks-untrusted").test_support().child(
                Alert::warning("hooks-untrusted-alert", text)
                    .title("Not trusted yet")
                    .small(),
            )
        });
        let refused = match &self.phase {
            Phase::Editing(Some(why)) => Some(
                div().id("hooks-refused").test_support().child(
                    Alert::error("hooks-refused-alert", why.clone())
                        .title("Not saved")
                        .small(),
                ),
            ),
            _ => None,
        };
        v_flex()
            .id("hooks-form")
            .test_support()
            .gap_3()
            .child(form)
            .children(untrusted)
            .children(refused)
            .child(self.footer(cx))
    }
}
