//! How the trigger dialog draws: its fields with what each lacks, those
//! fewer triggers need under Advanced, why rho refused, and its buttons.

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    alert::AlertVariant,
    button::{Button, ButtonVariants as _},
    collapsible::Collapsible,
    date_picker::{DatePicker, DatePickerState},
    dialog::DialogFooter,
    form::{field, h_form, Field},
    h_flex,
    input::Input,
    select::Select,
    tab::{Tab, TabBar},
    time_field::TimeField,
    v_flex, Disableable as _, IconName, Sizable as _,
};
use gpui_kit::{
    div, rems, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    SharedString, Styled as _, Window,
};

use super::{Choices, Goes, Problem, Runs, TriggerForm, Unit};
use crate::{
    design::space,
    settings_view::{
        configured::form::{alerted, lined, Lines},
        exit, settle,
    },
    typed::{textarea, OnRestart},
};

/// The width of the form's labels, in rems: "Permission" on a line.
const LABEL_REMS: f32 = 6.;

/// What `problem` says to do.
fn said(problem: Problem) -> &'static str {
    match problem {
        Problem::NameTaken => "There is a trigger of this name. Pick another.",
        Problem::Interval | Problem::Limit => "Type a whole number.",
        Problem::Moment => "Pick a date and time.",
        Problem::Check => "Type the command that checks.",
        Problem::Project => "Pick a project.",
        Problem::Session => "Pick a session.",
    }
}

/// `field`, with what it lacks, or else with `hint`.
fn hinted(
    field: Field,
    problem: Option<String>,
    id: &'static str,
    hint: Option<SharedString>,
) -> Field {
    match hint.filter(|_| problem.is_none()) {
        Some(hint) => field.description(hint),
        None => lined(field, problem, id),
    }
}

impl TriggerForm {
    fn saving(&self) -> bool {
        self.saves.is_busy()
    }

    /// A field labelled `label` with the select `id` of `state`.
    fn select<T: Clone + PartialEq + 'static>(
        &self,
        label: &'static str,
        id: &'static str,
        state: &Entity<Choices<T>>,
        placeholder: &'static str,
    ) -> Field {
        field().label(label).child(
            Select::new(state)
                .id(id)
                .accessibility_label(label)
                .placeholder(placeholder)
                .search_placeholder("Search…")
                .disabled(self.saving()),
        )
    }

    /// Whose clock a time is on, `whose` unless it is one and the same.
    fn clock(&self, whose: &str) -> Option<SharedString> {
        let same = self.machine.is_local() && cfg!(not(target_family = "wasm"));
        (!same).then(|| format!("On {whose}'s clock.").into())
    }

    fn moment(
        &self,
        label: &'static str,
        id: &'static str,
        state: &Entity<DatePickerState>,
        placeholder: &'static str,
    ) -> Field {
        field().label(label).child(
            div().id(id).test_support().w(rems(14.)).max_w_full().child(
                DatePicker::new(state)
                    .accessibility_label(label)
                    .placeholder(placeholder)
                    .cleanable(true)
                    .disabled(self.saving()),
            ),
        )
    }

    fn interval(&self, label: &'static str, cx: &mut Context<'_, Self>) -> Field {
        let units: &'static [Unit] = match self.unit {
            Unit::Seconds => &[Unit::Seconds, Unit::Minutes, Unit::Hours, Unit::Days],
            _ => &[Unit::Minutes, Unit::Hours, Unit::Days],
        };
        let at = units.iter().position(|unit| *unit == self.unit);
        let unit = TabBar::new("trigger-form-unit")
            .segmented()
            .selected_index(at.unwrap_or_default())
            .children(
                units
                    .iter()
                    .map(|unit| Tab::new().label(unit.label()).disabled(self.saving())),
            )
            .on_click(cx.listener(|this, ix: &usize, _, cx| {
                if let Some(unit) = units.get(*ix) {
                    this.unit = *unit;
                    this.edited(cx);
                }
            }));
        field().label(label).child(
            h_flex()
                .flex_wrap()
                .gap(space::SIBLING)
                .child(
                    div().flex_none().w(rems(4.5)).child(
                        Input::new(&self.every)
                            .id("trigger-form-every")
                            .aria_label(label)
                            .disabled(self.saving()),
                    ),
                )
                .child(unit),
        )
    }

    fn check(
        &self,
        label: &'static str,
        hint: Option<&'static str>,
        lines: &Lines<Problem>,
    ) -> Field {
        let check = field().label(label).child(
            Input::new(&self.check)
                .id("trigger-form-check")
                .disabled(self.saving()),
        );
        let problem = lines.at(Problem::Check);
        hinted(
            check,
            problem,
            "trigger-form-check-line",
            hint.map(Into::into),
        )
    }

    /// When it runs.
    fn schedule(
        &self,
        runs: Runs,
        lines: &Lines<Problem>,
        cx: &mut Context<'_, Self>,
    ) -> Vec<Field> {
        let mut fields = vec![self.select("Runs", "trigger-form-runs", &self.runs, "")];
        let interval = |label, cx: &mut Context<'_, Self>| {
            let problem = lines.at(Problem::Interval);
            lined(self.interval(label, cx), problem, "trigger-form-every-line")
        };
        match runs {
            Runs::Daily => {
                let time = field().label("At").child(
                    h_flex()
                        .id("trigger-form-daily")
                        .test_support()
                        .child(TimeField::new(&self.daily).disabled(self.saving())),
                );
                fields.push(match self.clock(&self.place) {
                    Some(clock) => time.description(clock),
                    None => time,
                });
            }
            Runs::Every => fields.push(interval("Every", cx)),
            Runs::OnceAt => fields.push(hinted(
                self.moment("At", "trigger-form-once", &self.once_at, "Date and time"),
                lines.at(Problem::Moment),
                "trigger-form-once-line",
                self.clock("this device"),
            )),
            Runs::OnceFound => {
                fields.push(self.check("Check", None, lines));
                fields.push(interval("Check every", cx));
            }
            Runs::ByHand => {}
        }
        fields
    }

    /// Where its prompt goes.
    fn place(&self, lines: &Lines<Problem>, cx: &mut Context<'_, Self>) -> [Field; 2] {
        let goes = TabBar::new("trigger-form-goes")
            .segmented()
            .selected_index(match self.goes {
                Goes::New => 0,
                Goes::Existing => 1,
            })
            .child(Tab::new().label("New session").disabled(self.saving()))
            .child(Tab::new().label("Existing session").disabled(self.saving()))
            .on_click(cx.listener(|this, ix: &usize, _, cx| {
                this.goes = if *ix == 1 { Goes::Existing } else { Goes::New };
                this.edited(cx);
            }));
        let place = match self.goes {
            Goes::New => lined(
                self.select(
                    "Project",
                    "trigger-form-project",
                    &self.project,
                    "Pick a project",
                ),
                lines.at(Problem::Project),
                "trigger-form-project-line",
            ),
            Goes::Existing => lined(
                self.select(
                    "Session",
                    "trigger-form-session",
                    &self.session,
                    "Pick a session",
                ),
                lines.at(Problem::Session),
                "trigger-form-session-line",
            ),
        };
        // In a row of its own, so that its track ends with its tabs.
        [field().label("Runs in").child(h_flex().child(goes)), place]
    }

    /// What fewer triggers need; none when there is nothing to set.
    fn advanced(&self, runs: Runs, lines: &Lines<Problem>) -> Vec<Field> {
        let mut fields = Vec::new();
        match runs {
            Runs::OnceAt => {}
            Runs::OnceFound => {
                let from = self.moment("Check from", "trigger-form-from", &self.checks_from, "Now");
                fields.push(match self.clock("this device") {
                    Some(clock) => from.description(clock),
                    None => from,
                });
            }
            Runs::Daily | Runs::Every | Runs::ByHand => {
                let hint = "Sends only lines it hasn't printed before. What it prints now \
                            counts as seen.";
                fields.push(self.check("Check", Some(hint), lines));
            }
        }
        if self.takes.limit && !runs.is_once() {
            let limit = field().label("Daily limit").child(
                div().w(rems(6.)).child(
                    Input::new(&self.limit)
                        .id("trigger-form-limit")
                        .disabled(self.saving()),
                ),
            );
            let problem = lines.at(Problem::Limit);
            fields.push(lined(limit, problem, "trigger-form-limit-line"));
        }
        if self.takes.agent_and_mode && self.goes == Goes::New {
            let agent = self.select("Agent", "trigger-form-agent", &self.agent, "");
            let unread = self.agents_unread.as_ref();
            let unread = unread.map(|why| format!("Couldn't read the agents: {why}"));
            fields.push(lined(agent, unread, "trigger-form-agent-line"));
            fields.push(self.select("Permissions", "trigger-form-mode", &self.mode, ""));
        }
        fields
    }

    fn footer(&self, cx: &mut Context<'_, Self>) -> DialogFooter {
        let label = if self.base.is_some() {
            "Save"
        } else {
            "Add trigger"
        };
        DialogFooter::new()
            .child(
                Button::new("trigger-form-cancel")
                    .outline()
                    .label("Cancel")
                    .on_click(cx.listener(|this, _, window, cx| exit::cancel(this, window, cx))),
            )
            .child(
                Button::new("trigger-form-save")
                    .primary()
                    .label(label)
                    .loading(self.saving())
                    .disabled(self.saving())
                    .on_click(cx.listener(|this, _, window, cx| settle::save(this, window, cx))),
            )
    }
}

impl Render for TriggerForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let problems = self.draft(cx).err().unwrap_or_default();
        let lines = Lines::of(
            problems,
            self.tried,
            |problem| (*problem, *problem != Problem::NameTaken),
            |problem| said(*problem).to_owned(),
        );
        let runs = self.runs(cx);
        let form = || h_form().label_width(window.rem_size() * LABEL_REMS);
        let name = field().label("Name").child(
            Input::new(&self.name)
                .id("trigger-form-name")
                .disabled(self.saving() || self.is_placed()),
        );
        let prompt = field().label("Prompt").items_start().child(
            div().id("trigger-form-prompt").test_support().child(
                textarea(&self.prompt, OnRestart::Waits(&self.waits))
                    .aria_label("Prompt")
                    .disabled(self.saving()),
            ),
        );
        let main = form()
            .child(lined(
                name,
                lines.at(Problem::NameTaken),
                "trigger-form-name-line",
            ))
            .child(prompt)
            .children(self.schedule(runs, &lines, cx))
            .children(self.place(&lines, cx));
        let fields = self.advanced(runs, &lines);
        let advanced = (!fields.is_empty()).then(|| {
            let toggle = Button::new("trigger-form-advanced")
                .ghost()
                .small()
                .ml_neg_2()
                .icon(if self.advanced {
                    IconName::ChevronDown
                } else {
                    IconName::ChevronRight
                })
                .label("Advanced")
                .aria_expanded(self.advanced)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.advanced = !this.advanced;
                    cx.notify();
                }));
            Collapsible::new()
                .gap_3()
                .open(self.advanced)
                .child(h_flex().child(toggle))
                .content(form().children(fields))
        });
        let lifts = self.is_agents && self.goes == Goes::New;
        let lifts = lifts.then(|| {
            alerted(
                "trigger-form-agents",
                AlertVariant::Warning,
                None,
                "An agent added this. Saving lifts its permission limit on new sessions.",
            )
        });
        v_flex()
            .id("trigger-form")
            .test_support()
            .gap_3()
            .child(main)
            .children(advanced)
            .children(lifts)
            .children(self.saves.alert("trigger-form-refused"))
            .child(self.footer(cx))
    }
}
