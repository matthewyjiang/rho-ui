//! The form's fields, each under its label with its help, or what rho said
//! is wrong with it. Whoever shows the form draws its title and Save.

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    form::{field, Field},
    h_flex,
    input::{Input, InputGroup},
    link::Link,
    select::Select,
    spinner::Spinner,
    v_flex, ActiveTheme as _, Disableable as _, Sizable as _, Size,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, AnyElement, App, Context, Entity, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _, Window,
};
use rho_ui_core::{SetupField, SetupInput, SetupKeyInput, SetupKind};

use super::{Control, Phase, ProviderForm, MODEL};
use crate::{
    auths::Login,
    design::{space, FIELD},
    sign_in::{browser_elsewhere, prompt_details},
};

/// What a field's line is for, which picks its color.
#[derive(Clone, Copy)]
enum Ink {
    Help,
    Warning,
    Problem,
}

impl Ink {
    fn color(self, cx: &App) -> Hsla {
        let theme = cx.theme();
        match self {
            Self::Help => theme.muted_foreground,
            Self::Warning => theme.warning,
            Self::Problem => theme.danger,
        }
    }
}

/// `text` under `field`.
fn under(field: Field, id: &str, line: Option<(SharedString, Ink)>) -> Field {
    let Some((text, ink)) = line else {
        return field;
    };
    let id = SharedString::from(format!("provider-form-{id}-line"));
    field.description_fn(move |_, cx| {
        div()
            .id(id.clone())
            .aria_label(text.clone())
            .test_support()
            .text_color(ink.color(cx))
            .child(text.clone())
    })
}

impl ProviderForm {
    /// Its primary button: Save, or Sign in.
    pub(crate) fn save_button(form: &Entity<Self>, cx: &App) -> Button {
        let this = form.read(cx);
        let form = form.clone();
        let busy = this.is_busy();
        Button::new("provider-form-save")
            .primary()
            .label(this.action())
            .loading(busy)
            .disabled(busy || !this.is_ready(cx))
            .on_click(move |_, window, cx| form.update(cx, |form, cx| form.save(window, cx)))
    }

    /// Its login under way: what to do in the browser, once that is known.
    /// Going back, or closing it, stops the login.
    fn login(&self, cx: &App) -> Option<AnyElement> {
        if !matches!(self.phase, Phase::LoggingIn) {
            return None;
        }
        let login = self.auths.read(cx).login(&self.machine);
        let prompt = login.and_then(Login::prompt);
        let waits = if prompt.is_some() {
            "Waiting for you to finish in the browser…"
        } else {
            "Starting sign-in…"
        };
        let details = prompt.map(|prompt| {
            let elsewhere = browser_elsewhere(&self.machine, prompt);
            prompt_details("provider-form", elsewhere, prompt, Size::Large, cx)
        });
        let waiting = h_flex()
            .gap(space::SIBLING)
            .text_sm()
            .text_color(cx.theme().muted_foreground)
            .child(Spinner::new().small())
            .child(div().min_w_0().child(waits));
        Some(
            v_flex()
                .gap(space::GROUP)
                .children(details)
                .child(waiting)
                .into_any_element(),
        )
    }

    /// What rho said of field `id`.
    fn blamed(&self, id: &str) -> Option<(SharedString, Ink)> {
        let problem = self.problem.as_ref()?;
        (problem.field.as_deref() == Some(id)).then(|| (problem.why.clone(), Ink::Problem))
    }

    fn row(&self, described: &SetupField, control: &Control, cx: &mut Context<'_, Self>) -> Field {
        let id = &described.id;
        let element = SharedString::from(format!("provider-form-{id}"));
        let label = SharedString::from(described.label.clone());
        let blamed = self.blamed(id);
        let saving = self.is_busy();
        let help = || described.help.clone().map(|help| (help.into(), Ink::Help));
        let row = field().label(label.clone());
        match control {
            Control::Text(input) => {
                // Kit's invalid frame, which only a group has.
                let group = InputGroup::new(SharedString::from(format!("{element}-group")))
                    .invalid(blamed.is_some())
                    .disabled(saving)
                    .input(Input::new(input).id(element).aria_label(label));
                under(row.child(group), id, blamed.or_else(help))
            }
            Control::Choice(select) => {
                let select = Select::new(select)
                    .id(element)
                    .accessibility_label(label)
                    .disabled(saving);
                under(row.child(select), id, blamed.or_else(help))
            }
            Control::Key(input) => {
                let env_key = self.env_key();
                let clears = self.removable() && self.keeps_key(cx);
                let box_ = Input::new(input)
                    .id(element)
                    .aria_label(label)
                    .with_size(FIELD)
                    .mask_toggle()
                    .disabled(saving || env_key);
                let line = h_flex()
                    .w_full()
                    .min_w_0()
                    .gap(space::SIBLING)
                    .child(div().flex_1().min_w_0().child(box_))
                    .when(clears, |line| {
                        line.child(
                            Button::new("provider-form-clear")
                                .outline()
                                .with_size(FIELD)
                                .label("Clear key")
                                .disabled(saving)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.clear_key(window, cx);
                                })),
                        )
                    });
                let said = blamed.or_else(|| self.key_note(cx)).or_else(help);
                let row = row.child(line);
                match (&described.input, said) {
                    (SetupInput::Key(key), None) if described.required => obtain(row, key),
                    (_, said) => under(row, id, said),
                }
            }
        }
    }

    /// What Save does to the saved key, where that isn't to keep it.
    fn key_note(&self, cx: &App) -> Option<(SharedString, Ink)> {
        if !self.removable() {
            return None;
        }
        if self.moved(cx) {
            let removes = "Address changed: saved key won't be sent. \
                           Leave blank to remove it, or enter a new key.";
            return Some((removes.into(), Ink::Warning));
        }
        self.clears_key
            .then(|| ("Saved key will be removed on save.".into(), Ink::Warning))
    }

    /// Where keys are to be kept, while nobody has chosen it.
    fn store_row(&self) -> Field {
        let select = Select::new(&self.store)
            .id("provider-form-store")
            .accessibility_label("Credential store")
            .disabled(self.is_busy());
        let help = "Keys saved in the file aren't encrypted.";
        under(
            field().label("Credential store").child(select),
            "store",
            Some((help.into(), Ink::Help)),
        )
    }

    /// The one field left once the provider lists no models.
    fn model_row(&self, why: &SharedString) -> Field {
        let blamed = self.blamed(MODEL);
        let input = InputGroup::new("provider-form-model-group")
            .invalid(blamed.is_some())
            .disabled(self.is_busy())
            .input(
                Input::new(&self.model)
                    .id("provider-form-model")
                    .aria_label("Model name"),
            );
        let line = blamed.or_else(|| Some((why.clone(), Ink::Help)));
        under(field().label("Model name").child(input), MODEL, line)
    }
}

/// How to get a key, under its `row`: a link where the provider has a page.
fn obtain(row: Field, key: &SetupKeyInput) -> Field {
    let text = SharedString::from(key.obtain.clone());
    let Some(url) = key.url.clone() else {
        return under(row, "key", Some((text, Ink::Help)));
    };
    let page = SharedString::from(url);
    row.description_fn(move |_, _| {
        h_flex().child(
            Link::new("provider-form-obtain")
                .href(page.clone())
                .child("Get a key"),
        )
    })
}

impl Render for ProviderForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        if let Some(login) = self.login(cx) {
            return login;
        }
        let rows: Vec<Field> = match &self.unlisted {
            Some(why) => vec![self.model_row(why)],
            None => self
                .controls
                .iter()
                .map(|(described, control)| self.row(described, control, cx))
                .collect(),
        };
        let whole = self
            .problem
            .as_ref()
            .filter(|problem| problem.field.is_none())
            .map(|problem| (problem.why.clone(), Ink::Problem));
        let help = self
            .method
            .help
            .clone()
            .filter(|_| self.unlisted.is_none())
            .map(|help| {
                let ink = match self.method.kind {
                    SetupKind::Form => Ink::Warning,
                    _ => Ink::Help,
                };
                (SharedString::from(help), ink)
            });
        let line = |id: &'static str, (text, ink): (SharedString, Ink), cx: &App| {
            div()
                .id(id)
                .aria_label(text.clone())
                .test_support()
                .text_sm()
                .text_color(ink.color(cx))
                .child(text)
        };
        v_flex()
            .id("provider-form")
            .test_support()
            .w_full()
            .min_w_0()
            .gap(space::GROUP)
            .children(help.map(|help| line("provider-form-help", help, cx)))
            .children(rows)
            .children(self.asks_store(cx).then(|| self.store_row()))
            .children(whole.map(|whole| line("provider-form-problem", whole, cx)))
            .into_any_element()
    }
}
