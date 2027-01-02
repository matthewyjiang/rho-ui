use gpui_kit::StatefulInteractiveElement as _;
use std::cell::RefCell;

use super::*;
use crate::{settings_view::reverting, updates::UpdateRho};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::div;

const SCOPE: &str = "All eligible accounts, now and in the future. Paired users who can use these models can see and refresh anonymous quotas.";

impl Monitor {
    pub(in super::super) fn section(&self, view: &WeakEntity<SettingsView>) -> Option<Section> {
        let visit = Visit {
            view: view.clone(),
            machine: self.machine.clone(),
            send: Rc::clone(&self.send),
        };
        self.form.as_ref().map(|form| form.section(&visit))
    }
}

pub(super) enum Prompt {
    Offer(String, Association),
    Url(String),
    Management {
        destination: String,
        base: String,
        association: Association,
    },
    Ready(String, Coverage, Association),
    Recovery(String),
    Problem(String),
    Message(String),
    /// A message that asks to update Rho there.
    OlderRho(String),
    Busy(&'static str),
}

impl Prompt {
    pub(super) fn message(text: &str) -> Self {
        Self::Message(text.into())
    }
    /// What its box holds at first, and again on Escape.
    fn opened_on(&self) -> &str {
        match self {
            Self::Url(url) => url,
            _ => "",
        }
    }
    fn input(&self, window: &mut Window, cx: &mut App) -> Option<Entity<InputState>> {
        let hint = match self {
            Self::Url(_) => {
                let text = self.opened_on().to_owned();
                return Some(cx.new(|cx| {
                    InputState::new(window, cx)
                        .default_value(text)
                        .placeholder("https://gateway.example/team/management.html")
                }));
            }
            Self::Management { .. } => "Management key",
            _ => return None,
        };
        Some(sign_in::key_box(hint, window, cx))
    }
}

pub(super) struct Form {
    prompt: Prompt,
    input: Option<Entity<InputState>>,
    answer: Rc<RefCell<Option<Sender<ChoiceMade>>>>,
    _events: Option<Subscription>,
}

impl Form {
    pub(super) fn busy(label: &'static str) -> Self {
        Self {
            prompt: Prompt::Busy(label),
            input: None,
            answer: Rc::default(),
            _events: None,
        }
    }

    pub(super) fn new(
        prompt: Prompt,
        answer: Sender<ChoiceMade>,
        window: &mut Window,
        cx: &mut Context<'_, SettingsView>,
    ) -> Self {
        let input = prompt.input(window, cx);
        let events = input.as_ref().map(|state| {
            state.update(cx, |s, cx| s.focus(window, cx));
            cx.subscribe_in(state, window, |this, source, event: &InputEvent, _, cx| {
                let Some(form) = this
                    .providers
                    .monitor
                    .as_ref()
                    .and_then(|w| w.form.as_ref())
                else {
                    return;
                };
                if form.input.as_ref() != Some(source) {
                    return;
                }
                match event {
                    InputEvent::PressEnter { .. } => form.submit(cx),
                    InputEvent::Change => cx.notify(),
                    _ => {}
                }
            })
        });
        Self {
            prompt,
            input,
            answer: Rc::new(RefCell::new(Some(answer))),
            _events: events,
        }
    }

    fn text(&self, cx: &App) -> String {
        self.input
            .as_ref()
            .map_or_else(String::new, |s| s.read(cx).value().trim().to_owned())
    }

    pub(super) fn back(&self) {
        self.finish(Some(ChoiceMade::Back));
    }

    fn finish(&self, answer: Option<ChoiceMade>) {
        if let (Some(tx), Some(value)) = (self.answer.borrow_mut().take(), answer) {
            let _ = tx.send(value);
        }
    }

    fn submit(&self, cx: &App) {
        let text = self.text(cx);
        let choice = match self.prompt {
            Prompt::Url(_) | Prompt::Management { .. } if text.is_empty() => return,
            Prompt::Url(_) | Prompt::Management { .. } => ChoiceMade::Text(text),
            _ => ChoiceMade::Next,
        };
        self.finish(Some(choice));
    }
}

impl Form {
    fn section(&self, visit: &Visit) -> Section {
        let title = match self.prompt {
            Prompt::Offer(..)
            | Prompt::Url(_)
            | Prompt::Management { .. }
            | Prompt::Ready(..)
            | Prompt::Recovery(_)
            | Prompt::Problem(_) => "CLIProxyAPI · Quota monitoring",
            _ => "CLIProxyAPI",
        };
        let section = Section::named(title);
        let submit = Submit {
            visit: visit.clone(),
            answer: Rc::downgrade(&self.answer),
        };
        let mut fields = Vec::new();
        let action = match &self.prompt {
            Prompt::Busy(label) => return section.item(summary(label, "")),
            Prompt::Message(text) => {
                fields.push(summary(text, ""));
                "Done"
            }
            Prompt::OlderRho(text) => {
                let machine = visit.machine.clone();
                fields.push(summary(text, ""));
                fields.push(SettingItem::render(move |_, _, _| {
                    UpdateRho::new("cp", &machine)
                }));
                "Done"
            }
            Prompt::Offer(text, association) => {
                fields.push(summary(text, SCOPE));
                if matches!(association, Association::Off) {
                    "Set up quotas"
                } else {
                    "Change monitoring"
                }
            }
            Prompt::Url(_) => {
                fields.push(self.editor("Management URL",
                    "Use the dashboard URL or the /v8/management root. HTTP requires a literal loopback address.",
                ));
                "Continue"
            }
            Prompt::Management {
                destination,
                base,
                association,
            } => {
                fields.push(summary(destination, &association.binding(base)));
                fields.push(self.editor(
                    "Management key",
                    "Not the model API key. This key may grant admin access. Trust the service and its plugins before testing. The test reads inventory without saving.",
                ));
                "Test connection"
            }
            Prompt::Ready(destination, coverage, association) => {
                let status = format!(
                    "{} eligible · {} skipped",
                    coverage.eligible, coverage.skipped
                );
                let scope = if coverage.skipped == 0 {
                    "Advertised plugin coverage"
                } else {
                    "Partial plugin coverage"
                };
                fields.push(summary(destination, &status));
                fields.push(note("cp-coverage", scope, SCOPE));
                if matches!(association, Association::Off) {
                    "Enable monitoring"
                } else {
                    "Replace monitoring"
                }
            }
            Prompt::Recovery(text) => {
                fields.push(summary("Enable not confirmed", text));
                "Retry"
            }
            Prompt::Problem(text) => {
                fields.push(summary("Monitoring not changed", text));
                "Retry"
            }
        };
        fields.push(self.actions(submit, action));
        section.items(together(fields))
    }

    fn actions(&self, submit: Submit, action: &'static str) -> SettingItem {
        let cancel = match self.prompt {
            Prompt::Message(_) | Prompt::OlderRho(_) => None,
            _ => Some("Cancel"),
        };
        let back = matches!(self.prompt, Prompt::Management { .. } | Prompt::Ready(..));
        let required = matches!(self.prompt, Prompt::Management { .. } | Prompt::Url(_));
        let input = self.input.clone();
        SettingItem::render(move |o, _, cx| {
            let skip = submit.clone();
            let edit = submit.clone();
            let next = submit.clone();
            let empty = required
                && input
                    .as_ref()
                    .is_some_and(|s| s.read(cx).value().trim().is_empty());
            h_flex()
                .w_full()
                .justify_end()
                .gap_2()
                .children(cancel.map(|label| {
                    Button::new("cp-cancel")
                        .outline()
                        .with_size(o.size())
                        .label(label)
                        .on_click(move |_, _, cx| skip.update(cx, |form, _| form.finish(None)))
                }))
                .when(back, |row| {
                    row.child(
                        Button::new("cp-change")
                            .outline()
                            .with_size(o.size())
                            .label("Change")
                            .on_click(move |_, _, cx| {
                                edit.update(cx, |form, _| form.back());
                            }),
                    )
                })
                .child(
                    Button::new("cp-next")
                        .primary()
                        .with_size(o.size())
                        .label(action)
                        .disabled(empty)
                        .on_click(move |_, _, cx| next.update(cx, Form::submit)),
                )
        })
        .keywords(["CLIProxyAPI"])
    }

    fn editor(&self, title: &'static str, hint: &'static str) -> SettingItem {
        let input = self.input.clone().expect("editor step");
        let masked = matches!(self.prompt, Prompt::Management { .. });
        let opened_on = SharedString::from(self.prompt.opened_on().to_owned());
        let field = SettingField::render(move |o, _, _| {
            let opened_on = opened_on.clone();
            let editor = Input::new(&input)
                .id("cp-input")
                .with_size(o.size())
                .when(masked, Input::mask_toggle);
            reverting(&input, move |_| opened_on.clone(), editor)
        });
        let item = SettingItem::new(title, field)
            .layout(Axis::Vertical)
            .keywords(["CLIProxyAPI"]);
        if hint.is_empty() {
            item
        } else {
            item.description(hint)
        }
    }
}

// Kit filters individual setting rows. A key must never match a search
// without its destination, disclosure and controls matching alongside it.
fn together(fields: Vec<SettingItem>) -> impl Iterator<Item = SettingItem> {
    use gpui_kit::component::text::Text;
    let mut terms = vec![SharedString::from("CLIProxyAPI")];
    for field in &fields {
        if let SettingItem::Item {
            title, description, ..
        } = field
        {
            terms.push(title.clone());
            if let Some(Text::String(text)) = description {
                terms.push(text.clone());
            }
        }
    }
    fields
        .into_iter()
        .map(move |item| item.keywords(terms.clone()))
}

fn summary(title: &str, hint: &str) -> SettingItem {
    note("cp-summary", title, hint)
}

fn note(id: &'static str, title: &str, hint: &str) -> SettingItem {
    use gpui_kit::component::ActiveTheme as _;
    let (title, hint) = (title.to_owned(), hint.to_owned());
    SettingItem::render(move |_, _, cx| {
        v_flex()
            .w_full()
            .min_w_0()
            .text_sm()
            .id(id)
            .test_support()
            .aria_label(format!("{title}: {hint}"))
            .child(title.clone())
            .when(!hint.is_empty(), |row| {
                row.child(
                    div()
                        .text_color(cx.theme().muted_foreground)
                        .child(hint.clone()),
                )
            })
    })
    .keywords(["CLIProxyAPI"])
}

impl Association {
    fn binding(self, base: &str) -> String {
        match self {
            Self::Off => format!("Monitor models at {base}"),
            Self::ThisProfile => format!("Replaces monitoring for {base}"),
            Self::Other => {
                format!("Replaces a different monitor and associates quotas with {base}")
            }
        }
    }
}

#[derive(Clone)]
struct Submit {
    visit: Visit,
    answer: std::rc::Weak<RefCell<Option<Sender<ChoiceMade>>>>,
}
impl Submit {
    fn update(&self, cx: &mut App, f: impl FnOnce(&Form, &App)) {
        let _ = self.visit.view.update(cx, |this, cx| {
            let Some(form) = self.visit.current(this, cx).and_then(|w| w.form.as_ref()) else {
                return;
            };
            if self.answer.ptr_eq(&Rc::downgrade(&form.answer)) {
                f(form, cx);
                cx.notify();
            }
        });
    }
}
