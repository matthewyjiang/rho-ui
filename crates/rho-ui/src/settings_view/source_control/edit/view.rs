//! How the Add and Edit dialog draws: its fields with what each lacks,
//! what saving an adapter allows, why the save didn't land, and its
//! buttons.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    alert::AlertVariant,
    button::{Button, ButtonVariants as _},
    dialog::DialogFooter,
    form::{field, h_form, v_form, Field},
    h_flex,
    input::Input,
    tab::{Tab, TabBar},
    v_flex, ActiveTheme as _, Disableable as _, Sizable as _,
};
use gpui_kit::{
    div, App, Context, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    SharedString, Styled as _, Window,
};
use rho_ui_core::{forge_host, takes_adapter, ForgeDraft, ForgeProblem, ForgeServer};

use super::{ForgeForm, Phase, Row, LABEL_REMS};
use crate::design::{problem_line, space};
use crate::settings_view::configured::form::{alerted, lined, refused, Lines};
use crate::settings_view::exit;
use crate::window_fit::Room;

/// Rho's page on what an adapter is and how to write one.
const ADAPTER_GUIDE: &str = "https://matthewyjiang.github.io/rho/integrations/forge-adapters";

/// Which field a problem shows by.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Spot {
    Host,
    Gh,
    Command,
    Variables,
}

/// Where `problem` shows, and whether only once Save was tried: a field
/// left empty isn't wrong while the user is still filling the form in.
fn spot(problem: &ForgeProblem) -> (Spot, bool) {
    match problem {
        ForgeProblem::HostMissing => (Spot::Host, true),
        ForgeProblem::HostInvalid | ForgeProblem::HostTaken => (Spot::Host, false),
        ForgeProblem::GhMissing => (Spot::Gh, true),
        ForgeProblem::GhInvalid => (Spot::Gh, false),
        ForgeProblem::CommandMissing => (Spot::Command, true),
        ForgeProblem::CommandBackslash
        | ForgeProblem::CommandUnsplit(_)
        | ForgeProblem::CommandRelative => (Spot::Command, false),
        ForgeProblem::VariableUnnamed(_) => (Spot::Variables, true),
        ForgeProblem::VariableInvalid(_) | ForgeProblem::VariableRepeated(_) => {
            (Spot::Variables, false)
        }
    }
}

/// What `problem` of `draft`, on `place`, says to do.
fn said(problem: &ForgeProblem, draft: &ForgeDraft, place: &str) -> String {
    match problem {
        ForgeProblem::HostMissing => "Type its host, such as git.example.com.".to_owned(),
        ForgeProblem::HostInvalid => {
            "Type the host alone, such as git.example.com, with no port or path.".to_owned()
        }
        ForgeProblem::HostTaken => format!(
            "{} has a forge on {place} already. Edit that one.",
            forge_host(&draft.host)
        ),
        ForgeProblem::GhMissing => "Type gh, or the path of the one to run.".to_owned(),
        ForgeProblem::GhInvalid => {
            "Type a name, an absolute path or one from ~/, with no arguments.".to_owned()
        }
        ForgeProblem::CommandMissing => "Type the command that runs it.".to_owned(),
        ForgeProblem::CommandBackslash => {
            "Quote a path with backslashes: \"C:\\Tools\\forge.exe\".".to_owned()
        }
        ForgeProblem::CommandUnsplit(why) => {
            format!("It doesn't split into arguments: {why}.")
        }
        ForgeProblem::CommandRelative => {
            "Start it with a name, an absolute path or one from ~/.".to_owned()
        }
        ForgeProblem::VariableUnnamed(_) => "Name each one.".to_owned(),
        // Not what was typed, which may be a token.
        ForgeProblem::VariableInvalid(_) => {
            "Type names only, with no = or space, and never a value.".to_owned()
        }
        ForgeProblem::VariableRepeated(ix) => {
            let name = draft.variables.get(*ix).map_or("", |it| it.name.trim());
            format!("{name} is there twice.")
        }
    }
}

impl ForgeForm {
    fn saving(&self) -> bool {
        matches!(self.phase, Phase::Saving)
    }

    /// The host, and what serves it, where that is a choice.
    fn head(
        &self,
        draft: &ForgeDraft,
        lines: &Lines<Spot>,
        cx: &mut Context<'_, Self>,
    ) -> Vec<Field> {
        let saving = self.saving();
        let host = field()
            .label("Host")
            .child(Input::new(&self.host).id("forge-host").disabled(saving));
        let mut fields = vec![lined(host, lines.at(Spot::Host), "forge-host-line")];
        if takes_adapter(&forge_host(&draft.host)) {
            let pick = cx.entity().downgrade();
            let servers = TabBar::new("forge-server")
                .segmented()
                .selected_index(usize::from(draft.served_by() == ForgeServer::Adapter))
                .child(Tab::new().label("GitHub Enterprise").disabled(saving))
                .child(Tab::new().label("Adapter").disabled(saving))
                .on_click(move |ix: &usize, _, cx| {
                    let server = if *ix == 1 {
                        ForgeServer::Adapter
                    } else {
                        ForgeServer::Gh
                    };
                    let _ = pick.update(cx, |this, cx| this.set_server(server, cx));
                });
            fields.push(field().label("Served by").child(servers));
        }
        fields
    }

    /// The program: `gh`, or the adapter's command.
    fn program(&self, draft: &ForgeDraft, lines: &Lines<Spot>) -> Field {
        let saving = self.saving();
        match draft.served_by() {
            ForgeServer::Gh => {
                let gh = field()
                    .label("Program")
                    .child(Input::new(&self.gh).id("forge-gh").disabled(saving));
                lined(gh, lines.at(Spot::Gh), "forge-gh-line")
            }
            ForgeServer::Adapter => {
                let input = Input::new(&self.command)
                    .id("forge-command")
                    .disabled(saving);
                let command = field().label("Command").child(input);
                let problem = lines.at(Spot::Command).map(SharedString::from);
                command.description_fn(move |_: &mut Window, cx: &mut App| {
                    about_adapters(problem.clone(), cx).into_any_element()
                })
            }
        }
    }

    /// The variables an adapter gets, by name, and where their values go.
    fn variables_field(&self, lines: &Lines<Spot>, cx: &mut Context<'_, Self>) -> Field {
        let add = cx.entity().downgrade();
        let rows = v_flex()
            .gap(space::SIBLING)
            .children(self.variables.iter().map(|row| self.variable(row, cx)))
            .child(
                h_flex().child(
                    Button::new("forge-variable-add")
                        .ghost()
                        .small()
                        .icon(Lucide::Plus)
                        .label("Add variable")
                        .disabled(self.saving())
                        .on_click(move |_, window, cx| {
                            let _ = add.update(cx, |this, cx| this.add_variable(window, cx));
                        }),
                ),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(format!(
                        "Names only. Set each value, such as a token, in your login environment \
                         on {}.",
                        self.target.place
                    )),
            );
        let field = field().label("Environment").items_start().child(rows);
        lined(field, lines.at(Spot::Variables), "forge-variables-line")
    }

    /// One variable: the name the adapter sees, and the one it's read from.
    fn variable(&self, row: &Row, cx: &Context<'_, Self>) -> impl IntoElement {
        let (saving, key) = (self.saving(), row.key);
        let id = |part: &str| SharedString::from(format!("forge-variable-{part}-{key}"));
        let remove = cx.entity().downgrade();
        h_flex()
            .gap(space::SIBLING)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(Input::new(&row.name).id(id("name")).disabled(saving)),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child("from"),
            )
            .child(
                div().flex_1().min_w_0().child(
                    Input::new(&row.source)
                        .id(id("source"))
                        .prefix("$")
                        .disabled(saving),
                ),
            )
            .child(
                Button::new(id("remove"))
                    .ghost()
                    .icon(Lucide::X)
                    .accessibility_label("Remove variable")
                    .disabled(saving)
                    .on_click(move |_, _, cx| {
                        let _ = remove.update(cx, |this, cx| this.remove_variable(key, cx));
                    }),
            )
    }

    /// What saving `draft` lets happen that it doesn't show: an adapter runs
    /// with all the person's rights, and `gh` sends its token to a host the
    /// person didn't type.
    fn warning(&self, draft: &ForgeDraft) -> Option<String> {
        let place = &self.target.place;
        match draft.served_by() {
            ForgeServer::Adapter => Some(format!(
                "Rho runs this program on {place} with all your rights and no sandbox."
            )),
            ForgeServer::Gh if self.linked.as_ref() == Some(&forge_host(&draft.host)) => {
                Some(format!(
                    "This host comes from the pull request's link. Add it only if you trust it: \
                     gh sends it any GH_ENTERPRISE_TOKEN set on {place}."
                ))
            }
            ForgeServer::Gh => None,
        }
    }

    /// Cancel and Save.
    fn footer(&self, cx: &mut Context<'_, Self>) -> DialogFooter {
        let saving = self.saving();
        let (cancel, submit) = (cx.entity().downgrade(), cx.entity().downgrade());
        let label = if self.base.is_new() {
            "Add forge"
        } else {
            "Save"
        };
        DialogFooter::new()
            .child(
                Button::new("forge-cancel")
                    .outline()
                    .label("Cancel")
                    .on_click(move |_, window, cx| {
                        let _ = cancel.update(cx, |this, cx| exit::cancel(this, window, cx));
                    }),
            )
            .child(
                Button::new("forge-save")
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

/// What an adapter is, and where to read how to write one, over what the
/// command lacks.
fn about_adapters(problem: Option<SharedString>, cx: &App) -> impl IntoElement {
    let about = h_flex()
        .flex_wrap()
        .gap_x_1()
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .child(
            div()
                .min_w_0()
                .child("A program that connects this forge to Rho."),
        )
        .child(
            Button::new("forge-adapter-guide")
                .link()
                .xsmall()
                .label("Adapter guide")
                .on_click(|_, _, cx| cx.open_url(ADAPTER_GUIDE)),
        );
    v_flex()
        .gap_1()
        .child(about)
        .children(problem.map(|text| problem_line("forge-command-line", text, cx)))
}

impl Render for ForgeForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let draft = self.draft(cx);
        let place = &self.target.place;
        let lines = Lines::of(self.problems(&draft, cx), self.tried, spot, |problem| {
            said(problem, &draft, place)
        });
        // Beside its label a field would have too little room in a phone's.
        let narrow = Room::of(window) == Room::Page;
        let label = window.rem_size() * LABEL_REMS;
        let fields = || {
            if narrow {
                v_form()
            } else {
                h_form().label_width(label)
            }
        };
        let form = fields()
            .children(self.head(&draft, &lines, cx))
            .child(self.program(&draft, &lines));
        let adapter = draft.served_by() == ForgeServer::Adapter;
        let variables = adapter.then(|| {
            div()
                .border_t_1()
                .border_color(cx.theme().border)
                .pt_3()
                .child(fields().child(self.variables_field(&lines, cx)))
        });
        let warning = self.warning(&draft);
        let warning =
            warning.map(|text| alerted("forge-warning", AlertVariant::Warning, None, text));
        let refusal = match &self.phase {
            Phase::Editing(Some(why)) => Some(refused("forge-refused", why)),
            _ => None,
        };
        v_flex()
            .id("forge-form")
            .test_support()
            .gap_3()
            .child(form)
            .children(variables)
            .children(warning)
            .children(refusal)
            .child(self.footer(cx))
    }
}
