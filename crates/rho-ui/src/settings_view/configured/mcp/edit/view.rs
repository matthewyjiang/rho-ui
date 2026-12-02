//! How the Add and Edit dialog draws: its fields with what each lacks,
//! where it saves, why the daemon refused, and its buttons.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    alert::Alert,
    button::{Button, ButtonVariants as _},
    dialog::DialogFooter,
    form::{field, h_form, Field},
    h_flex,
    input::Input,
    tab::{Tab, TabBar},
    v_flex, ActiveTheme as _, Disableable as _, Icon, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, App, Context, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    SharedString, Styled as _, Window,
};
use rho_ui_core::{DraftProblem, McpRuns, McpSave, McpServerDraft};

use super::{Phase, ServerForm, Test, LABEL_REMS};
use crate::design::space;

/// Which field a problem shows by.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Spot {
    Name,
    Command,
    Url,
    Values,
}

/// Where `problem` shows, and whether only once Save was tried: a field
/// left empty isn't wrong while the user is still filling the form in.
fn spot(problem: &DraftProblem) -> (Spot, bool) {
    match problem {
        DraftProblem::NameMissing => (Spot::Name, true),
        DraftProblem::NameInvalid | DraftProblem::NameTaken => (Spot::Name, false),
        DraftProblem::CommandMissing => (Spot::Command, true),
        DraftProblem::CommandUnsplit(_) => (Spot::Command, false),
        DraftProblem::UrlMissing => (Spot::Url, true),
        DraftProblem::UrlNotHttp => (Spot::Url, false),
        DraftProblem::ValueNameMissing(_) | DraftProblem::EnvVarMissing(_) => (Spot::Values, true),
        DraftProblem::ValueNameInvalid(_) | DraftProblem::ValueNameRepeated(_) => {
            (Spot::Values, false)
        }
    }
}

/// What `problem` of `draft`, on `place`, says to do.
fn said(problem: &DraftProblem, draft: &McpServerDraft, place: &str) -> String {
    let value = |ix: &usize| {
        draft
            .values
            .get(*ix)
            .map_or("", |value| value.name.trim())
            .to_owned()
    };
    match problem {
        DraftProblem::NameMissing => "Name it.".to_owned(),
        DraftProblem::NameInvalid => "Use letters, digits, - and _ only.".to_owned(),
        DraftProblem::NameTaken => {
            format!("{} is taken on {place}. Pick another name.", draft.identity)
        }
        DraftProblem::CommandMissing => "Type the command that starts it.".to_owned(),
        DraftProblem::CommandUnsplit(why) => format!("It doesn't split into arguments: {why}."),
        DraftProblem::UrlMissing => "Type its URL.".to_owned(),
        DraftProblem::UrlNotHttp => "Start it with https://.".to_owned(),
        DraftProblem::ValueNameMissing(_) => "Name each one.".to_owned(),
        DraftProblem::ValueNameInvalid(ix) => format!(
            "{} can't be stored under that name: use letters, digits, - and _.",
            value(ix)
        ),
        DraftProblem::ValueNameRepeated(ix) => format!("{} is there twice.", value(ix)),
        DraftProblem::EnvVarMissing(ix) => format!("Name the variable {} reads.", value(ix)),
    }
}

/// A field's line: what it lacks, in the danger color, else `hint`.
fn line(
    problem: Option<String>,
    hint: Option<&'static str>,
    id: &'static str,
) -> Option<impl Fn(&mut Window, &mut App) -> gpui_kit::AnyElement> {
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

impl ServerForm {
    /// What each field of `draft` lacks: those left empty only once Save
    /// was tried, and one line a field.
    fn lines(&self, draft: &McpServerDraft) -> Lines {
        let mut lines: Vec<(Spot, String)> = Vec::new();
        for problem in self.problems(draft) {
            let (at, when_tried) = spot(&problem);
            if (self.tried || !when_tried) && !lines.iter().any(|(it, _)| *it == at) {
                lines.push((at, said(&problem, draft, &self.target.place)));
            }
        }
        Lines(lines)
    }

    /// The name, and how it runs.
    fn head(&self, lines: &Lines, cx: &mut Context<'_, Self>) -> [Field; 2] {
        let saving = matches!(self.phase, Phase::Saving);
        let editing = self.save == McpSave::Edit;
        let hint = if editing {
            "A server keeps its name. To rename it, add it again."
        } else {
            "Letters, digits, - and _."
        };
        let mut name = field().label("Name").child(
            Input::new(&self.name)
                .id("mcp-name")
                .disabled(saving || editing),
        );
        if let Some(line) = line(lines.at(Spot::Name), Some(hint), "mcp-name-line") {
            name = name.description_fn(line);
        }
        let pick = cx.entity().downgrade();
        let runs = field().label("Runs").child(
            TabBar::new("mcp-runs")
                .segmented()
                .selected_index(match self.runs {
                    McpRuns::Command => 0,
                    McpRuns::Url => 1,
                })
                .child(Tab::new().label("Command").disabled(saving))
                .child(Tab::new().label("URL").disabled(saving))
                .on_click(move |ix: &usize, _, cx| {
                    let runs = if *ix == 1 {
                        McpRuns::Url
                    } else {
                        McpRuns::Command
                    };
                    let _ = pick.update(cx, |this, cx| this.set_runs(runs, cx));
                }),
        );
        [name, runs]
    }

    /// The command and its folder, or the URL.
    fn reach(&self, lines: &Lines) -> Vec<Field> {
        let saving = matches!(self.phase, Phase::Saving);
        match self.runs {
            McpRuns::Command => {
                let mut command = field()
                    .label("Command")
                    .child(Input::new(&self.command).id("mcp-command").disabled(saving));
                let hint = "Split into arguments as a shell would; no shell runs it.";
                if let Some(line) = line(lines.at(Spot::Command), Some(hint), "mcp-command-line") {
                    command = command.description_fn(line);
                }
                let folder = field()
                    .label("Folder")
                    .child(Input::new(&self.folder).id("mcp-folder").disabled(saving));
                vec![command, folder]
            }
            McpRuns::Url => {
                let mut url = field()
                    .label("URL")
                    .child(Input::new(&self.url).id("mcp-url").disabled(saving));
                if let Some(line) = line(lines.at(Spot::Url), None, "mcp-url-line") {
                    url = url.description_fn(line);
                }
                vec![url]
            }
        }
    }

    /// The variables or headers, with where their values go.
    fn values_field(&self, lines: &Lines, cx: &mut Context<'_, Self>) -> Field {
        let (noun, label) = match self.runs {
            McpRuns::Command => ("variable", "Environment"),
            McpRuns::Url => ("header", "Headers"),
        };
        let note = h_flex()
            .gap(space::PART)
            .text_xs()
            .text_color(cx.theme().muted_foreground)
            .child(Icon::new(Lucide::Lock).xsmall())
            .child(format!(
                "Values go to Rho's credential store on {}, never into config.toml.",
                self.target.place
            ));
        let rows = self.rows().render(noun, &self.phase, cx);
        let mut values = field()
            .label(label)
            .items_start()
            .child(v_flex().gap(space::PART).child(rows).child(note));
        if let Some(line) = line(lines.at(Spot::Values), None, "mcp-values-line") {
            values = values.description_fn(line);
        }
        values
    }

    /// Test connection, Cancel and Save.
    fn footer(&self, cx: &mut Context<'_, Self>) -> DialogFooter {
        let saving = matches!(self.phase, Phase::Saving);
        let (cancel, submit, test) = (
            cx.entity().downgrade(),
            cx.entity().downgrade(),
            cx.entity().downgrade(),
        );
        let testing = matches!(self.test, Test::Running { .. });
        let label = match self.save {
            McpSave::Edit => "Save",
            McpSave::Add => "Add server",
        };
        DialogFooter::new()
            .child(
                Button::new("mcp-test")
                    .outline()
                    .icon(Lucide::Play)
                    .label("Test connection")
                    .loading(testing)
                    .disabled(saving || testing)
                    .tooltip("Starts it as a session would, lists its tools, and stops it. Saves nothing.")
                    .on_click(move |_, _, cx| {
                        let _ = test.update(cx, ServerForm::test_connection);
                    }),
            )
            .child(div().flex_1())
            .child(
                Button::new("mcp-cancel")
                    .outline()
                    .label("Cancel")
                    .disabled(saving)
                    .on_click(move |_, window, cx| {
                        let _ = cancel.update(cx, |this, cx| this.cancel(window, cx));
                    }),
            )
            .child(
                Button::new("mcp-save")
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

impl Render for ServerForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let draft = self.draft(cx);
        let lines = self.lines(&draft);
        let form = h_form()
            .label_width(window.rem_size() * LABEL_REMS)
            .children(self.head(&lines, cx))
            .children(self.reach(&lines))
            .child(self.values_field(&lines, cx));
        let theme = cx.theme();
        let saved_in = h_flex()
            .gap(space::SIBLING)
            .px_3()
            .py_2()
            .rounded(theme.radius)
            .border_1()
            .border_color(theme.border)
            .text_sm()
            .child(
                Icon::new(Lucide::Server)
                    .small()
                    .text_color(theme.muted_foreground),
            )
            .child(format!(
                "Saved in {} on {}. Every session there can use it.",
                self.target.config, self.target.place
            ));
        let tested = match &self.test {
            Test::Said(tested) => Some(tested.alert("mcp-tested", cx)),
            Test::Idle | Test::Running { .. } => None,
        };
        let refused = match &self.phase {
            Phase::Editing(Some(why)) => Some(
                // Kit's Alert doesn't register for tests; its wrapper does.
                div().id("mcp-refused").test_support().child(
                    Alert::error("mcp-refused-alert", why.clone())
                        .title("Not saved")
                        .small(),
                ),
            ),
            _ => None,
        };
        v_flex()
            .id("mcp-form")
            .test_support()
            .gap_3()
            .child(form)
            .child(saved_in)
            .children(tested)
            .children(refused)
            .child(self.footer(cx))
    }
}
