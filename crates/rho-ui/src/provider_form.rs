//! The form that sets a provider up, as rho describes it: its fields, in
//! their order, each with rho's label and help. First-run setup draws it as
//! a page and Settings in a dialog ([`dialog`]), so a provider is set up the
//! same way in both, and as in rho's terminal UI.
//!
//! Nothing typed leaves the form before its Save. Rho then checks it with
//! the provider and keeps all of it or none, and an answer that refuses it
//! names the field to blame.

mod dialog;
mod view;

use gpui_kit::component::{
    input::{InputEvent, InputState},
    select::{SelectEvent, SelectItem, SelectState},
    IndexPath,
};
use gpui_kit::{
    App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable as _, SharedString,
    Subscription, Task, Window,
};
use rho_ui_core::{
    CredentialStoreKind, ProviderEntry, ProviderSetupResponse, SetupField, SetupInput, SetupKey,
    SetupKeyInput, SetupKeyScope, SetupKind, SetupMethod, SetupSubmit, StoreSelectedBy,
};

use crate::{
    auths::{same_form, Auths, AuthsEvent, LoginOf, Providers, SetupFailed},
    machines::MachineId,
    sign_in::key_box,
};

pub(crate) use dialog::{open, open_for};

/// The field the model is typed in, which rho blames by this ID.
const MODEL: &str = "model";

/// Where rho can keep keys, as the person picks it.
const STORES: [(CredentialStoreKind, &str, &str); 2] = [
    (CredentialStoreKind::Os, "os", "OS keyring"),
    (CredentialStoreKind::File, "file", "File"),
];

/// What came of a Save.
#[derive(Clone, Debug)]
pub(crate) enum FormEvent {
    /// Rho saved it, or its login signed in.
    Connected(Connected),
    /// Rho can't save keys in its credential store.
    StoreUnavailable,
}

/// What a form set up.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Connected {
    pub(crate) provider: String,
    pub(crate) auth: String,
}

/// What the form is at.
enum Phase {
    Editing,
    /// What it holds is on its way to rho.
    Saving(#[expect(dead_code, reason = "dropping it drops the answer")] Task<()>),
    /// Its login waits for the browser.
    LoggingIn,
}

/// One choice of a [`SetupInput::Choice`].
#[derive(Clone, PartialEq, Eq)]
struct Pick {
    value: SharedString,
    label: SharedString,
}

impl SelectItem for Pick {
    type Value = SharedString;

    fn title(&self) -> SharedString {
        self.label.clone()
    }

    fn value(&self) -> &SharedString {
        &self.value
    }
}

/// What a field is edited in.
enum Control {
    Text(Entity<InputState>),
    Choice(Entity<SelectState<Vec<Pick>>>),
    Key(Entity<InputState>),
}

/// What rho said of the last Save.
struct Problem {
    /// The field to blame, if one is.
    field: Option<String>,
    why: SharedString,
}

pub(crate) struct ProviderForm {
    auths: Entity<Auths>,
    machine: MachineId,
    title: SharedString,
    method: SetupMethod,
    /// The fields of [`Self::method`], in its order.
    controls: Vec<(SetupField, Control)>,
    /// Whether the saved key goes on Save.
    clears_key: bool,
    /// Where keys are to be kept, asked while nobody has chosen it: rho's
    /// default is picked, unless rho can't reach it.
    store: Entity<SelectState<Vec<Pick>>>,
    /// Why rho has no models to list, which asks for one by its name.
    unlisted: Option<SharedString>,
    model: Entity<InputState>,
    problem: Option<Problem>,
    phase: Phase,
    _edits: Vec<Subscription>,
}

impl EventEmitter<FormEvent> for ProviderForm {}

impl ProviderForm {
    /// The form of `method`, one of `entry`'s, on `machine`. `None` for one
    /// that asks for what this version can't draw.
    pub(crate) fn new(
        auths: &Entity<Auths>,
        machine: &MachineId,
        entry: &ProviderEntry,
        method: &SetupMethod,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Entity<Self>> {
        if !draws(method) {
            return None;
        }
        // An edit's label names the server; a sign-in's says only how.
        let title = if method.edit || method.provider.is_none() {
            method.label.clone()
        } else {
            entry.name.clone()
        };
        let (auths, machine, method) = (auths.clone(), machine.clone(), method.clone());
        Some(cx.new(|cx| Self::build(auths, machine, title, method, window, cx)))
    }

    fn build(
        auths: Entity<Auths>,
        machine: MachineId,
        title: String,
        method: SetupMethod,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        let mut edits = Vec::new();
        let mut controls = Vec::new();
        for field in &method.fields {
            let first = field.input.default_value().unwrap_or_default().to_owned();
            let control = match &field.input {
                SetupInput::Key(key) => {
                    let hint = match key.state {
                        SetupKey::Stored => "Saved key",
                        _ if field.required => "",
                        _ => "Optional",
                    };
                    let input = key_box(hint, window, cx);
                    edits.push(Self::follow(&input, None, window, cx));
                    Control::Key(input)
                }
                SetupInput::Choice { options, .. } => {
                    let picks: Vec<Pick> = options
                        .iter()
                        .map(|option| Pick {
                            value: option.value.clone().into(),
                            label: option.label.clone().into(),
                        })
                        .collect();
                    let at = picks.iter().position(|pick| *pick.value == *first);
                    let at = at.map(|row| IndexPath::default().row(row));
                    let select = cx.new(|cx| SelectState::new(picks, at, window, cx));
                    edits.push(cx.subscribe(&select, |this, _, _: &SelectEvent<_>, cx| {
                        this.problem = None;
                        cx.notify();
                    }));
                    Control::Choice(select)
                }
                _ => {
                    let input = cx.new(|cx| InputState::new(window, cx).default_value(first));
                    edits.push(Self::follow(&input, Some(&field.id), window, cx));
                    Control::Text(input)
                }
            };
            controls.push((field.clone(), control));
        }
        let stores = STORES
            .iter()
            .map(|(_, value, label)| Pick {
                value: (*value).into(),
                label: (*label).into(),
            })
            .collect();
        let default = method
            .store
            .as_ref()
            .filter(|store| store.unreachable.is_none())
            .and_then(|status| STORES.iter().position(|(kind, _, _)| *kind == status.store))
            .map(|row| IndexPath::default().row(row));
        let store = cx.new(|cx| SelectState::new(stores, default, window, cx));
        edits.push(cx.subscribe(&store, |this, _, _: &SelectEvent<_>, cx| {
            this.problem = None;
            cx.notify();
        }));
        let model = cx.new(|cx| InputState::new(window, cx));
        edits.push(Self::follow(&model, None, window, cx));
        edits.push(cx.observe(&auths, |this, _, cx| {
            this.follow_store(cx);
            cx.notify();
        }));
        edits.push(cx.subscribe(&auths, Self::on_auths));
        // Whoever showed it left: a login nobody sees any more ends.
        edits.push(cx.on_release(|this, cx| {
            let logs_in = this.method.kind == SetupKind::Login && this.is_busy();
            if logs_in {
                let machine = this.machine.clone();
                this.auths
                    .update(cx, |auths, cx| auths.cancel_login(&machine, cx));
            }
        }));
        Self {
            auths,
            machine,
            title: title.into(),
            method,
            controls,
            clears_key: false,
            store,
            unlisted: None,
            model,
            problem: None,
            phase: Phase::Editing,
            _edits: edits,
        }
    }

    /// Saves on Enter in `input`, and drops what rho said of it as it
    /// changes. A key typed for one address goes as `address` changes: it
    /// may be another server's.
    fn follow(
        input: &Entity<InputState>,
        id: Option<&str>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Subscription {
        let address = id == Some("address");
        cx.subscribe_in(
            input,
            window,
            move |this, _, event, window, cx| match event {
                InputEvent::PressEnter { .. } => this.save(window, cx),
                InputEvent::Change => {
                    if address {
                        this.empty_key(window, cx);
                        this.show_kept(window, cx);
                    }
                    this.problem = None;
                    cx.notify();
                }
                _ => {}
            },
        )
    }

    pub(crate) fn title(&self) -> SharedString {
        self.title.clone()
    }

    pub(crate) fn method(&self) -> &SetupMethod {
        &self.method
    }

    /// Whether a Save is under way, its login included.
    pub(crate) fn is_busy(&self) -> bool {
        !matches!(self.phase, Phase::Editing)
    }

    /// Takes the method as rho offers it now where only its credential store
    /// changed, as when one was chosen for it meanwhile.
    fn follow_store(&mut self, cx: &App) {
        if self.is_busy() {
            return;
        }
        let Some(Providers::Ready(entries)) = self.auths.read(cx).providers(&self.machine) else {
            return;
        };
        let now = entries
            .iter()
            .flat_map(|entry| &entry.setup.methods)
            .find(|method| method.id == self.method.id)
            .filter(|now| now.revision != self.method.revision && same_form(now, &self.method));
        if let Some(now) = now {
            self.method = now.clone();
        }
    }

    fn on_auths(&mut self, _: Entity<Auths>, event: &AuthsEvent, cx: &mut Context<'_, Self>) {
        let AuthsEvent::LoginEnded {
            machine,
            of: LoginOf::Provider(auth),
            ended,
        } = event
        else {
            return;
        };
        let its = *machine == self.machine && self.method.auth.as_ref() == Some(auth);
        if !its || self.method.kind != SetupKind::Login || !self.is_busy() {
            return;
        }
        self.phase = Phase::Editing;
        match ended {
            Ok(()) => cx.emit(FormEvent::Connected(Connected {
                provider: self.method.provider.clone().unwrap_or_default(),
                auth: auth.clone(),
            })),
            Err(ended) => self.refuse(ended.message()),
        }
        cx.notify();
    }

    /// What the keyboard goes to first: the field rho blames, else the first
    /// one with nothing in it, else the first.
    pub(crate) fn first_focus(&self, cx: &App) -> Option<FocusHandle> {
        if self.unlisted.is_some() {
            return Some(self.model.read(cx).focus_handle(cx));
        }
        let blamed = self
            .problem
            .as_ref()
            .and_then(|problem| problem.field.as_ref());
        let handle = |control: &Control| match control {
            Control::Text(input) | Control::Key(input) => input.read(cx).focus_handle(cx),
            Control::Choice(select) => select.read(cx).focus_handle(cx),
        };
        let blamed = self
            .controls
            .iter()
            .find(|(field, _)| Some(&field.id) == blamed);
        let blank = self.controls.iter().find(|(field, control)| {
            field.required && !self.keeps_key(cx) && Self::text(control, cx).is_empty()
        });
        let (_, control) = blamed.or(blank).or_else(|| self.controls.first())?;
        Some(handle(control))
    }

    fn text(control: &Control, cx: &App) -> String {
        match control {
            Control::Text(input) | Control::Key(input) => input.read(cx).value().trim().to_owned(),
            Control::Choice(select) => select
                .read(cx)
                .selected_value()
                .map_or_else(String::new, ToString::to_string),
        }
    }

    fn key_input(&self) -> Option<&Entity<InputState>> {
        self.controls.iter().find_map(|(_, control)| match control {
            Control::Key(input) => Some(input),
            Control::Text(_) | Control::Choice(_) => None,
        })
    }

    fn empty_key(&self, window: &mut Window, cx: &mut App) {
        if let Some(key) = self.key_input() {
            key.update(cx, |key, cx| {
                if !key.value().is_empty() {
                    key.set_value("", window, cx);
                }
            });
        }
    }

    /// The saved key, while rho has one this form may change.
    fn saved_key(&self) -> Option<&SetupKeyInput> {
        self.method
            .key()
            .filter(|key| key.state == SetupKey::Stored)
    }

    /// Whether the key comes from rho's environment, which this can't change.
    fn env_key(&self) -> bool {
        let key = self.method.key();
        key.is_some_and(|key| key.state == SetupKey::Environment)
    }

    /// Whether the address typed is one the saved key must not go to.
    fn moved(&self, cx: &App) -> bool {
        let address = self
            .controls
            .iter()
            .find(|(field, _)| field.id == "address");
        self.saved_key()
            .zip(address)
            .is_some_and(|(key, (field, control))| {
                field
                    .input
                    .default_value()
                    .is_some_and(|saved| !key.scope.keeps(saved, &Self::text(control, cx)))
            })
    }

    /// Whether Save leaves the saved key as it is, unless a new one is typed.
    fn keeps_key(&self, cx: &App) -> bool {
        self.saved_key().is_some() && !self.clears_key && !self.moved(cx)
    }

    /// Whether the saved key can be removed here: one kept for an exact
    /// address, or that the provider can't go without, can't.
    fn removable(&self) -> bool {
        self.saved_key()
            .is_some_and(|key| key.scope == SetupKeyScope::Server)
            && self
                .controls
                .iter()
                .any(|(field, control)| matches!(control, Control::Key(_)) && !field.required)
    }

    /// Has the empty key box say whether the saved key stays.
    fn show_kept(&self, window: &mut Window, cx: &mut App) {
        let hint = if self.keeps_key(cx) {
            "Saved key"
        } else if self.removable() {
            "Optional"
        } else {
            return;
        };
        if let Some(key) = self.key_input() {
            key.update(cx, |key, cx| key.set_placeholder(hint, window, cx));
        }
    }

    fn clear_key(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.empty_key(window, cx);
        self.clears_key = true;
        self.show_kept(window, cx);
        self.problem = None;
        cx.notify();
    }

    /// The key Save sends: a new one, blank to remove the saved one, or
    /// `None` to leave it.
    fn key(&self, cx: &App) -> Option<String> {
        let typed = self
            .key_input()
            .map(|key| key.read(cx).value().trim().to_owned())
            .filter(|key| !key.is_empty());
        typed
            .or_else(|| (self.clears_key || (self.removable() && self.moved(cx))).then(String::new))
    }

    /// Whether to ask where keys are kept: Save writes one, and nobody has
    /// chosen yet.
    fn asks_store(&self, cx: &App) -> bool {
        self.key(cx).is_some()
            && self
                .method
                .store
                .as_ref()
                .is_some_and(|store| store.selected_by == StoreSelectedBy::Default)
    }

    /// The store picked, where one is asked for.
    fn picked_store(&self, cx: &App) -> Option<CredentialStoreKind> {
        if !self.asks_store(cx) {
            return None;
        }
        let picked = self.store.read(cx).selected_value()?;
        STORES
            .iter()
            .find(|(_, value, _)| *value == picked.as_ref())
            .map(|(kind, _, _)| *kind)
    }

    /// Whether Save has all it needs, as far as is known here.
    fn is_ready(&self, cx: &App) -> bool {
        if self.asks_store(cx) && self.picked_store(cx).is_none() {
            return false;
        }
        if self.unlisted.is_some() {
            return !self.model.read(cx).value().trim().is_empty();
        }
        self.controls.iter().all(|(field, control)| {
            !field.required
                || !Self::text(control, cx).is_empty()
                || (matches!(control, Control::Key(_)) && (self.keeps_key(cx) || self.env_key()))
        })
    }

    fn submit(&self, cx: &App) -> SetupSubmit {
        let values = self
            .controls
            .iter()
            .filter(|(_, control)| !matches!(control, Control::Key(_)))
            .map(|(field, control)| (field.id.clone(), Self::text(control, cx)))
            .collect();
        SetupSubmit {
            method: self.method.clone(),
            values,
            key: self.key(cx),
            model: self
                .unlisted
                .is_some()
                .then(|| self.model.read(cx).value().trim().to_owned()),
        }
    }

    /// Sends what the form holds to rho, once: another Save waits for its
    /// answer.
    pub(crate) fn save(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.is_busy() || !self.is_ready(cx) {
            return;
        }
        self.problem = None;
        if let Some(edit) = self.edit_of_name(cx) {
            self.title = edit.label.clone().into();
            self.show_again(edit, window, cx);
            cx.notify();
            return;
        }
        let submit = self.submit(cx);
        let store = self.picked_store(cx);
        let machine = self.machine.clone();
        let answer = self
            .auths
            .update(cx, |auths, cx| auths.set_up(&machine, submit, store, cx));
        self.phase = Phase::Saving(cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.phase = Phase::Editing;
                this.answered(answer, window, cx);
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// The form of the server that has the name typed for a new one, which
    /// is changed there instead.
    fn edit_of_name(&self, cx: &App) -> Option<SetupMethod> {
        if self.method.provider.is_some() {
            return None;
        }
        let (_, name) = self.controls.iter().find(|(field, _)| field.id == "name")?;
        let name = Self::text(name, cx);
        let Some(Providers::Ready(entries)) = self.auths.read(cx).providers(&self.machine) else {
            return None;
        };
        let mut methods = entries.iter().flat_map(|entry| &entry.setup.methods);
        methods
            .find(|method| method.edit && method.provider.as_ref() == Some(&name))
            .cloned()
    }

    fn answered(
        &mut self,
        answer: Result<ProviderSetupResponse, SetupFailed>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        match answer {
            Ok(ProviderSetupResponse::Connected(connected)) => {
                self.empty_key(window, cx);
                cx.emit(FormEvent::Connected(Connected {
                    provider: connected.provider,
                    auth: connected.auth,
                }));
                return;
            }
            Ok(ProviderSetupResponse::LoginStarted { .. }) => {
                self.phase = Phase::LoggingIn;
                return;
            }
            Ok(ProviderSetupResponse::Manual { reason, .. }) => self.unlisted = Some(reason.into()),
            Ok(ProviderSetupResponse::Invalid { field, message, .. }) => {
                let field = field.filter(|id| {
                    id == MODEL || self.controls.iter().any(|(field, _)| field.id == *id)
                });
                if field.as_deref() != Some(MODEL) {
                    self.unlisted = None;
                }
                self.problem = Some(Problem {
                    field,
                    why: message.into(),
                });
            }
            Ok(_) => self.refuse("Update Rho UI to use this sign-in method."),
            Err(SetupFailed::Store) => {
                cx.emit(FormEvent::StoreUnavailable);
                return;
            }
            Err(SetupFailed::Changed(now)) => {
                self.refuse("Settings changed elsewhere. Review them, then save again.");
                if let Some(now) = now {
                    self.show_again(*now, window, cx);
                }
            }
            Err(SetupFailed::Refused(why)) => self.refuse(why),
        }
        if let Some(first) = self.first_focus(cx) {
            first.focus(window, cx);
        }
    }

    fn refuse(&mut self, why: impl Into<SharedString>) {
        self.problem = Some(Problem {
            field: None,
            why: why.into(),
        });
    }

    /// Takes `method` as rho offers it now, with its saved values in place
    /// of what was typed.
    fn show_again(&mut self, method: SetupMethod, window: &mut Window, cx: &mut Context<'_, Self>) {
        let problem = self.problem.take();
        let fresh = Self::build(
            self.auths.clone(),
            self.machine.clone(),
            self.title.to_string(),
            method,
            window,
            cx,
        );
        *self = fresh;
        self.problem = problem;
    }

    /// What its primary button says.
    fn action(&self) -> &'static str {
        if self.unlisted.is_some() {
            "Save anyway"
        } else if self.method.kind == SetupKind::Login {
            "Sign in"
        } else if self.method.edit {
            "Save"
        } else {
            "Save and connect"
        }
    }
}

/// Whether this version can draw `method`'s form.
pub(crate) fn draws(method: &SetupMethod) -> bool {
    matches!(method.kind, SetupKind::Form | SetupKind::Login)
        && method.fields.iter().all(|field| {
            matches!(
                field.input,
                SetupInput::Text { .. }
                    | SetupInput::Address { .. }
                    | SetupInput::Region { .. }
                    | SetupInput::Choice { .. }
                    | SetupInput::Key(_)
            )
        })
}
