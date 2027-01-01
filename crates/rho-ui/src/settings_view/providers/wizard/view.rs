use gpui_kit::StatefulInteractiveElement as _;
use std::cell::{Cell, RefCell};

use super::*;
use crate::updates::UpdateRho;
use gpui_kit::component::input::Input;

const SCOPE: &str = "All eligible accounts, now and in the future. Paired users who can use these models can see and refresh anonymous quotas.";

impl Api {
    fn label(self) -> &'static str {
        match self {
            Self::Responses => "Responses",
            Self::Chat => "Chat Completions",
        }
    }
}

impl Wizard {
    pub(in super::super) fn connected(
        &self,
        view: &WeakEntity<SettingsView>,
        auths: &Auths,
    ) -> Option<SettingItem> {
        let Profile::Installed(address, auth) = &self.profile else {
            return None;
        };
        let visit = self.visit(view);
        let auth = auth.clone();
        let busy = auths.store_busy(&self.machine) || self.running.is_some() || self.stale;
        let resume = self.saved.is_some() && !busy;
        let field = SettingField::render(move |o, _, _| {
            let edit = visit.clone();
            let monitor = visit.clone();
            let logout = visit.clone();
            h_flex()
                .gap_2()
                .child(
                    Button::new("cp-edit")
                        .outline()
                        .with_size(o.size())
                        .label("Edit")
                        .disabled(busy)
                        .on_click(move |_, window, cx| edit.start(Start::Edit, window, cx)),
                )
                .when(resume, |row| {
                    row.child(
                        Button::new("cp-monitor")
                            .outline()
                            .with_size(o.size())
                            .label("Set up quotas")
                            .on_click(move |_, window, cx| {
                                monitor.start(Start::Monitor, window, cx);
                            }),
                    )
                })
                .when_some(auth.clone(), |row, auth| {
                    row.child(
                        Button::new("cp-sign-out")
                            .outline()
                            .with_size(o.size())
                            .label("Sign out")
                            .tooltip("Remove the saved key for this address, not the profile")
                            .disabled(busy)
                            .on_click(move |_, window, cx| {
                                logout.start(Start::SignOut(auth.clone()), window, cx);
                            }),
                    )
                })
        });
        let item = SettingItem::new("CLIProxyAPI", field).description(format!(
            "{} · {}",
            address.base,
            address.api.label()
        ));
        Some(if resume {
            item.layout(Axis::Vertical)
        } else {
            item
        })
    }

    pub(in super::super) fn section(&self, view: &WeakEntity<SettingsView>) -> Option<Section> {
        self.form
            .as_ref()
            .map(|form| form.section(&self.visit(view)))
    }
}

impl Visit {
    fn start(&self, start: Start, window: &mut Window, cx: &mut App) {
        let _ = self
            .view
            .update(cx, |this, cx| self.begin(this, start, window, cx));
    }
}

pub(super) enum Prompt {
    Address(Address),
    Key(Address, KeyPrompt),
    RetryDiscovery(bool),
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
            Self::Address(address) => &address.base,
            Self::Url(url) => url,
            _ => "",
        }
    }
    fn input(&self, window: &mut Window, cx: &mut App) -> Option<Entity<InputState>> {
        let hint = match self {
            Self::Address(_) => {
                let text = self.opened_on().to_owned();
                return Some(cx.new(|cx| InputState::new(window, cx).default_value(text)));
            }
            Self::Url(_) => {
                let text = self.opened_on().to_owned();
                return Some(cx.new(|cx| {
                    InputState::new(window, cx)
                        .default_value(text)
                        .placeholder("https://gateway.example/team/management.html")
                }));
            }
            Self::Key(_, KeyPrompt::Optional) => "Leave blank to use no key",
            Self::Key(_, KeyPrompt::Keep) => "Leave blank to keep the saved key",
            Self::Management { .. } => "Management key",
            _ => return None,
        };
        Some(sign_in::key_box(hint, window, cx))
    }
}

pub(super) struct Form {
    prompt: Prompt,
    input: Option<Entity<InputState>>,
    api: Cell<Api>,
    answer: Rc<RefCell<Option<Sender<ChoiceMade>>>>,
    _events: Option<Subscription>,
}

impl Form {
    pub(super) fn confirming_key(&self) -> bool {
        matches!(self.prompt, Prompt::Key(..))
    }

    pub(super) fn busy(label: &'static str) -> Self {
        Self {
            prompt: Prompt::Busy(label),
            input: None,
            api: Cell::new(Api::Responses),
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
        let api = if let Prompt::Address(a) = &prompt {
            a.api
        } else {
            Api::Responses
        };
        let events = input.as_ref().map(|state| {
            state.update(cx, |s, cx| s.focus(window, cx));
            cx.subscribe_in(state, window, |this, source, event: &InputEvent, _, cx| {
                let Some(form) = this.providers.wizard.as_ref().and_then(|w| w.form.as_ref())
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
            api: Cell::new(api),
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
            Prompt::Address(_) | Prompt::Url(_) | Prompt::Management { .. } if text.is_empty() => {
                return
            }
            Prompt::Address(_) => ChoiceMade::Address(Address {
                base: text,
                api: self.api.get(),
            }),
            Prompt::Key(_, KeyPrompt::Unavailable) => ChoiceMade::Back,
            Prompt::Key(..) => ChoiceMade::Save((!text.is_empty()).then_some(text)),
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
            Prompt::Address(_) => {
                fields.push(self.editor("Base URL", ""));
                fields.push(self.api_choice(visit, submit.clone()));
                "Continue"
            }
            Prompt::Key(address, key) => self.key_fields(address, key, &mut fields),
            Prompt::RetryDiscovery(unchecked) => {
                let warning = if *unchecked {
                    "API key not verified"
                } else {
                    ""
                };
                fields.push(summary("Provider saved · Discovery failed", warning));
                "Retry discovery"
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

    fn key_fields(
        &self,
        address: &Address,
        key: &KeyPrompt,
        fields: &mut Vec<SettingItem>,
    ) -> &'static str {
        fields.push(summary(&address.base, address.api.label()));
        fields.push(match key {
            KeyPrompt::Environment => note(
                "cp-key-status",
                "Using the environment key",
                "Remove the override to replace it.",
            ),
            KeyPrompt::Unavailable => note(
                "cp-key-status",
                "Credential store unavailable",
                "Choose a working store below, then check the address again.",
            ),
            KeyPrompt::ChooseStore(blank) => note(
                "cp-key-status",
                match blank { Blank::Keep => "Keep the saved API key", Blank::NoKey => "No API key" },
                "To enter a different key, choose a credential store below, then review the address.",
            ),
            _ => self.editor("API key (optional)", ""),
        });
        if matches!(key, KeyPrompt::Unavailable) {
            "Check address"
        } else {
            "Save and discover models"
        }
    }

    fn api_choice(&self, visit: &Visit, pick: Submit) -> SettingItem {
        let items = [Api::Responses, Api::Chat].map(|api| Choice {
            label: api.label().into(),
            value: api.label().into(),
        });
        let api = choices::field(
            "cp-api".into(),
            "API".into(),
            &visit.machine,
            items.to_vec(),
            Some((self.api.get().label().into(), choices::Layout::Stacked)),
            move |v, _, cx| {
                pick.update(cx, |form, _| {
                    form.api.set(if v.as_ref() == Api::Chat.label() {
                        Api::Chat
                    } else {
                        Api::Responses
                    });
                });
            },
        );
        SettingItem::new("API", api).layout(Axis::Vertical)
    }

    fn actions(&self, submit: Submit, action: &'static str) -> SettingItem {
        let cancel = match self.prompt {
            Prompt::Message(_) | Prompt::OlderRho(_) => None,
            Prompt::Address(_) | Prompt::Key(..) => Some("Cancel"),
            Prompt::RetryDiscovery(_) => Some("Done"),
            _ => Some("Skip"),
        };
        let back = matches!(
            self.prompt,
            Prompt::Key(
                _,
                KeyPrompt::Optional
                    | KeyPrompt::Keep
                    | KeyPrompt::Environment
                    | KeyPrompt::ChooseStore(_)
            ) | Prompt::Management { .. }
                | Prompt::Ready(..)
        );
        let required = matches!(
            self.prompt,
            Prompt::Address(_) | Prompt::Management { .. } | Prompt::Url(_)
        );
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
        let masked = matches!(self.prompt, Prompt::Key(..) | Prompt::Management { .. });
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
