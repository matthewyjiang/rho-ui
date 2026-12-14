//! A Providers visit owns a single setup conversation. The page supplies user
//! choices; only the selected connection can supply the next confirmation.

mod monitoring;
mod view;

use std::rc::Rc;

use futures::channel::oneshot::{channel, Sender};
use gpui_kit::{AppContext as _, AsyncWindowContext, Global, Task};
use rho_ui_core::Daemon;

use super::*;

pub(crate) use monitoring::{Association, Availability, Coverage, Diagnosis, Inspection};
use view::{Form, Prompt};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Api {
    Responses,
    Chat,
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Address {
    pub base: String,
    pub api: Api,
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) enum Profile {
    New(Address),
    Installed(Address, Option<String>),
}

impl Profile {
    fn address(&self) -> &Address {
        match self {
            Self::New(a) | Self::Installed(a, _) => a,
        }
    }
}

pub(crate) enum Blank {
    Keep,
    NoKey,
}

pub(crate) enum KeyPrompt {
    Optional,
    Keep,
    Environment,
    ChooseStore(Blank),
    Unavailable,
}

pub(crate) struct Discovery {
    pub profile: Profile,
    pub models: Option<usize>,
    pub unchecked: bool,
}

/// Actions, not RPCs. A visit's adapter retains the opaque confirmations;
/// neither a credential nor a receipt belongs in the Settings model.
pub(crate) enum Intent {
    Preview(Address, Sender<Result<(Address, KeyPrompt), &'static str>>),
    Save(Option<String>, Sender<Result<Discovery, &'static str>>),
    Discover(Sender<Option<usize>>),
    Reload(Sender<Option<Profile>>),
    SignOut(String, Sender<Result<Profile, &'static str>>),
    Inspect(Sender<Availability>),
    Destination(String, Sender<Result<(Inspection, String), Diagnosis>>),
    Test(String, Sender<Result<Coverage, Diagnosis>>),
    Enable(Sender<Result<bool, &'static str>>),
    Discard,
}

pub(crate) type Dispatch = Rc<dyn Fn(Intent)>;
type OpenVisit = dyn Fn(&MachineId) -> Option<(Profile, Dispatch)>;
pub(crate) struct Mount(pub Rc<OpenVisit>);

enum After {
    Preview,
    Write,
}

enum Start {
    Edit,
    SignOut(String),
    Monitor,
}

impl Global for Mount {}

pub(super) struct Wizard {
    machine: MachineId,
    daemon: Daemon,
    profile: Profile,
    stale: bool,
    saved: Option<String>,
    store: Option<CredentialStoreStatus>,
    store_version: Rc<()>,
    send: Dispatch,
    form: Option<Form>,
    running: Option<Task<()>>,
}

impl SettingsView {
    pub(super) fn sync_wizard(&mut self, machine: &MachineId, cx: &App) {
        let Some(mount) = cx.try_global::<Mount>() else {
            return;
        };
        let Some(daemon) = self.providers_daemon(machine, cx) else {
            self.providers.wizard = None;
            return;
        };
        if let Some(w) = self
            .providers
            .wizard
            .as_mut()
            .filter(|w| w.machine == *machine && w.daemon.is_same_connection(&daemon))
        {
            let store = self.providers.auths.read(cx).store(machine);
            if store != w.store.as_ref() {
                w.store = store.cloned();
                w.review_store();
            }
            return;
        }
        self.providers.wizard = (mount.0)(machine).map(|(profile, send)| Wizard {
            machine: machine.clone(),
            daemon,
            profile,
            stale: false,
            saved: None,
            store: self.providers.auths.read(cx).store(machine).cloned(),
            store_version: Rc::default(),
            send,
            form: None,
            running: None,
        });
    }
}

#[derive(Clone)]
struct Visit {
    view: WeakEntity<SettingsView>,
    machine: MachineId,
    daemon: Daemon,
    send: Dispatch,
}

impl Wizard {
    pub(super) fn review_store(&mut self) {
        self.store_version = Rc::default();
        if let Some(form) = &self.form {
            if form.confirming_key() {
                form.back();
            }
        }
    }

    fn visit(&self, view: &WeakEntity<SettingsView>) -> Visit {
        Visit {
            view: view.clone(),
            machine: self.machine.clone(),
            daemon: self.daemon.clone(),
            send: Rc::clone(&self.send),
        }
    }
}

impl Visit {
    fn current<'a>(&self, this: &'a mut SettingsView, cx: &App) -> Option<&'a mut Wizard> {
        let daemon = this.providers_daemon(&self.machine, cx)?;
        if !daemon.is_same_connection(&self.daemon) {
            return None;
        }
        this.providers
            .wizard
            .as_mut()
            .filter(|w| Rc::ptr_eq(&w.send, &self.send))
    }

    fn begin(
        &self,
        this: &mut SettingsView,
        start: Start,
        window: &mut Window,
        cx: &mut Context<'_, SettingsView>,
    ) {
        let Some(wizard) = self.current(this, cx) else {
            return;
        };
        if wizard.running.is_some() || wizard.stale {
            return;
        }
        let address = wizard.profile.address().clone();
        let saved = wizard.saved.clone();
        let visit = self.clone();
        wizard.running = Some(cx.spawn_in(window, async move |_, cx| {
            match start {
                Start::SignOut(auth) => {
                    visit.sign_out(auth, cx).await;
                }
                Start::Edit => {
                    visit.inference(address, cx).await;
                }
                Start::Monitor => {
                    if let Some(summary) = saved.filter(|_| visit.machine.is_local()) {
                        visit.monitor(address.base, summary, cx).await;
                    }
                }
            }
            visit.update(cx, |w, _, _| {
                w.form = None;
                w.running = None;
            });
        }));
        this.panel
            .update(cx, |panel, cx| panel.set_query("", window, cx));
        cx.notify();
    }

    fn update<T>(
        &self,
        cx: &mut AsyncWindowContext,
        f: impl FnOnce(&mut Wizard, &mut Window, &mut Context<'_, SettingsView>) -> T,
    ) -> Option<T> {
        self.view
            .update_in(cx, |this, window, cx| {
                let w = self.current(this, cx)?;
                let answer = f(w, window, cx);
                cx.notify();
                Some(answer)
            })
            .ok()
            .flatten()
    }

    // Navigation cancels the visit. An unanswered request on the current
    // connection instead supplies the step's explicit failure outcome.
    async fn request<T>(
        &self,
        cx: &mut AsyncWindowContext,
        label: &'static str,
        lost: T,
        request: impl FnOnce(Sender<T>) -> Intent,
    ) -> Option<T> {
        let (tx, rx) = channel();
        self.update(cx, |w, _, _| {
            w.form = Some(Form::busy(label));
            (self.send)(request(tx));
        })?;
        let result = rx.await.unwrap_or(lost);
        self.update(cx, |_, _, _| {})?;
        Some(result)
    }

    async fn ask(&self, cx: &mut AsyncWindowContext, prompt: Prompt) -> Option<ChoiceMade> {
        let (tx, rx) = channel();
        self.view
            .update_in(cx, |this, window, cx| {
                let panel = this.panel.clone();
                let w = self.current(this, cx)?;
                panel.update(cx, |panel, cx| panel.set_query("", window, cx));
                w.form = Some(Form::new(prompt, tx, window, cx));
                cx.notify();
                Some(())
            })
            .ok()
            .flatten()?;
        rx.await.ok()
    }

    async fn message(&self, cx: &mut AsyncWindowContext, text: &str) {
        self.ask(cx, Prompt::message(text)).await;
    }

    async fn recheck(&self, problem: &str, after: After, cx: &mut AsyncWindowContext) {
        let refreshed = self
            .request(cx, "Checking current provider…", None, Intent::Reload)
            .await;
        self.update(cx, |w, _, _| {
            if let Some(Some(profile)) = refreshed {
                if matches!(after, After::Write) || profile != w.profile {
                    w.saved = None;
                }
                w.profile = profile;
            } else {
                w.saved = None;
                w.stale = true;
            }
        });
        self.message(cx, problem).await;
    }

    async fn sign_out(&self, auth: String, cx: &mut AsyncWindowContext) -> Option<()> {
        match self
            .request(
                cx,
                "Signing out…",
                Err("Sign-out not confirmed. Check the current provider."),
                |tx| Intent::SignOut(auth, tx),
            )
            .await?
        {
            Ok(profile) => self.update(cx, |w, _, _| {
                w.profile = profile;
                w.saved = None;
            }),
            Err(why) => {
                self.recheck(why, After::Write, cx).await;
                None
            }
        }
    }

    async fn inference(&self, mut address: Address, cx: &mut AsyncWindowContext) -> Option<()> {
        loop {
            let ChoiceMade::Address(candidate) = self.ask(cx, Prompt::Address(address)).await?
            else {
                return None;
            };
            let version = self.update(cx, |w, _, _| Rc::clone(&w.store_version))?;
            let preview = self
                .request(
                    cx,
                    "Checking address…",
                    Err("Couldn’t check the address. Review the provider and try again."),
                    |tx| Intent::Preview(candidate, tx),
                )
                .await?;
            let (destination, key) = match preview {
                Ok(preview) => preview,
                Err(problem) => {
                    self.recheck(problem, After::Preview, cx).await;
                    return None;
                }
            };
            address = destination.clone();
            if !self.update(cx, |w, _, _| Rc::ptr_eq(&version, &w.store_version))? {
                continue;
            }
            let ChoiceMade::Save(replacement) = self.ask(cx, Prompt::Key(destination, key)).await?
            else {
                continue;
            };
            if !self.update(cx, |w, _, _| Rc::ptr_eq(&version, &w.store_version))? {
                continue;
            }
            let saved = self
                .request(
                    cx,
                    "Saving and discovering models…",
                    Err("Save not confirmed. Check the current provider."),
                    |tx| Intent::Save(replacement, tx),
                )
                .await?;
            match saved {
                Ok(saved) => return self.saved(saved, cx).await,
                Err(problem) => {
                    self.recheck(problem, After::Write, cx).await;
                    return None;
                }
            }
        }
    }

    async fn saved(&self, saved: Discovery, cx: &mut AsyncWindowContext) -> Option<()> {
        let base = saved.profile.address().base.clone();
        self.update(cx, |w, _, _| {
            w.profile = saved.profile;
            if self.machine.is_local() {
                w.saved = Some(
                    if saved.unchecked {
                        "Provider saved · Discovery failed · API key not verified"
                    } else {
                        "Provider saved · Discovery failed"
                    }
                    .into(),
                );
            }
        })?;
        let mut count = saved.models;
        while count.is_none() {
            self.ask(cx, Prompt::RetryDiscovery(saved.unchecked))
                .await?;
            count = self
                .request(cx, "Discovering models…", None, Intent::Discover)
                .await?;
        }
        let mut summary = match count? {
            1 => String::from("Provider saved · 1 model found"),
            n => format!("Provider saved · {n} models found"),
        };
        if saved.unchecked {
            summary.push_str(" · API key not verified");
        }
        if self.machine.is_local() {
            self.update(cx, |w, _, _| w.saved = Some(summary.clone()))?;
            self.monitor(base, summary, cx).await
        } else {
            self.message(cx, &summary).await;
            Some(())
        }
    }
}

enum ChoiceMade {
    Address(Address),
    Save(Option<String>),
    Text(String),
    Next,
    Back,
}

#[derive(Clone)]
pub(super) struct Open {
    id: SharedString,
    visit: Visit,
}
impl Open {
    pub(super) fn pick(
        &self,
        auth: &SharedString,
        this: &mut SettingsView,
        window: &mut Window,
        cx: &mut Context<'_, SettingsView>,
    ) -> bool {
        if auth != &self.id {
            return false;
        }
        self.visit.begin(this, Start::Edit, window, cx);
        true
    }
}

pub(super) fn offer(
    wizard: Option<&Wizard>,
    mut items: Vec<Choice>,
    mut keywords: Vec<SharedString>,
    view: &WeakEntity<SettingsView>,
) -> (Vec<Choice>, Vec<SharedString>, Option<Open>) {
    let open = wizard
        .filter(|w| !w.stale && w.running.is_none() && matches!(w.profile, Profile::New(_)))
        .map(|w| {
            let id = SharedString::from("Set up CLIProxyAPI");
            let label = SharedString::from("CLIProxyAPI");
            keywords.push(label.clone());
            items.push(Choice {
                value: id.clone(),
                label,
            });
            Open {
                id,
                visit: w.visit(view),
            }
        });
    (items, keywords, open)
}
