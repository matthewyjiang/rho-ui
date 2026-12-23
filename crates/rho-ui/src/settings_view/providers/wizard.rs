//! A Providers visit owns a single setup conversation. The page supplies user
//! choices; only the selected connection can supply the next confirmation.

mod monitoring;
mod session;
mod view;
use session::Session;

use std::rc::Rc;

use futures::channel::oneshot::{channel, Sender};
use gpui_kit::{AppContext as _, AsyncWindowContext, Task};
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
    pub models: Option<u32>,
    pub unchecked: bool,
}

/// Actions, not RPCs. A visit's adapter retains the opaque confirmations;
/// neither a credential nor a receipt belongs in the Settings model.
pub(crate) enum Intent {
    Preview(Address, Sender<Result<(Address, KeyPrompt), &'static str>>),
    Save(Option<String>, Sender<Result<Discovery, &'static str>>),
    Discover(Sender<Result<Option<u32>, &'static str>>),
    Reload(Sender<Option<Profile>>),
    SignOut(String, Sender<Result<Profile, &'static str>>),
    Inspect(Sender<Availability>),
    Destination(String, Sender<Result<(Inspection, String), Diagnosis>>),
    Test(String, Sender<Result<Coverage, Diagnosis>>),
    Enable(Sender<Result<bool, &'static str>>),
    #[cfg(test)]
    Discard,
}

#[cfg(test)]
pub(crate) type Dispatch = Rc<dyn Fn(Intent)>;
#[cfg(test)]
type OpenVisit = dyn Fn(&MachineId) -> Option<(Profile, Dispatch)>;
#[cfg(test)]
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

#[cfg(test)]
impl gpui_kit::Global for Mount {}

pub(super) struct Wizard {
    machine: MachineId,
    profile: Profile,
    stale: bool,
    saved: Option<String>,
    store: Option<CredentialStoreStatus>,
    store_version: Rc<()>,
    checking_store: Option<Task<()>>,
    send: Rc<Session>,
    form: Option<Form>,
    running: Option<Task<()>>,
}

/// Why the profile couldn't be read or shown.
#[derive(Clone, Copy)]
pub(super) enum Problem {
    /// Rho there is too old to set it up.
    OlderRho,
    Said(&'static str),
}

impl Problem {
    pub(super) fn words(self) -> &'static str {
        match self {
            Self::OlderRho => session::UPDATE,
            Self::Said(words) => words,
        }
    }
}

pub(super) struct Load {
    machine: MachineId,
    daemon: Daemon,
    task: Option<Task<()>>,
    pub(super) problem: Option<Problem>,
}

impl Load {
    pub(super) fn reading(&self) -> bool {
        self.task.is_some()
    }
}

impl SettingsView {
    pub(super) fn sync_wizard(&mut self, machine: &MachineId, cx: &mut Context<'_, Self>) {
        let Some(daemon) = self.providers_daemon(machine, cx) else {
            self.providers.load = None;
            self.providers.wizard = None;
            return;
        };
        if self
            .providers
            .load
            .as_ref()
            .is_some_and(|load| load.machine == *machine && load.daemon.is_same_connection(&daemon))
        {
            if let Some(w) = &mut self.providers.wizard {
                let store = self.providers.auths.read(cx).store(machine).cloned();
                if store != w.store {
                    if w.store.is_some() {
                        w.review_store();
                        w.refresh_method(cx);
                    }
                    w.store = store;
                }
            }
            return;
        }
        self.providers.wizard = None;
        #[cfg(test)]
        let id = machine.clone();
        let connection = daemon.clone();
        let task = cx.spawn(async move |this, cx| {
            #[cfg(test)]
            let fixture = cx.update(|cx| cx.try_global::<Mount>().and_then(|mount| (mount.0)(&id)));
            #[cfg(test)]
            if let Some((profile, send)) = fixture {
                let _ = this.update(cx, |this, cx| {
                    this.loaded(
                        Ok(Some(profile)),
                        Session::fixture(connection, send, cx),
                        cx,
                    );
                });
                return;
            }
            let result = session::read(&connection).await;
            let _ = this.update(cx, |this, cx| {
                this.loaded(result, Session::new(connection, cx), cx);
            });
        });
        self.providers.load = Some(Load {
            machine: machine.clone(),
            daemon,
            task: Some(task),
            problem: None,
        });
    }

    fn loaded(
        &mut self,
        result: Result<Option<Profile>, Problem>,
        session: Session,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(load) = &mut self.providers.load else {
            return;
        };
        load.task = None;
        match result {
            Ok(Some(profile)) => {
                self.providers.wizard = Some(Wizard {
                    machine: load.machine.clone(),
                    profile,
                    stale: false,
                    saved: None,
                    store: self.providers.auths.read(cx).store(&load.machine).cloned(),
                    store_version: Rc::default(),
                    checking_store: None,
                    send: Rc::new(session),
                    form: None,
                    running: None,
                });
            }
            Err(problem) => load.problem = Some(problem),
            Ok(None) => {}
        }
        cx.notify();
    }
}
#[derive(Clone)]
struct Visit {
    view: WeakEntity<SettingsView>,
    machine: MachineId,
    send: Rc<Session>,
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

    fn refresh_method(&mut self, cx: &mut Context<'_, SettingsView>) {
        let Profile::Installed(address, auth) = &mut self.profile else {
            return;
        };
        *auth = None;
        let expected = address.clone();
        let visit = self.visit(&cx.entity().downgrade());
        self.checking_store = Some(cx.spawn(async move |this, cx| {
            let current = visit.send.reload().await;
            let _ = this.update(cx, |this, cx| {
                let Some(w) = visit.current(this, cx) else {
                    return;
                };
                w.checking_store = None;
                if w.profile.address() != &expected || w.stale {
                    return;
                }
                let problem = match current {
                    Some(Profile::Installed(actual, method)) if actual == expected => {
                        w.profile = Profile::Installed(actual, method);
                        None
                    }
                    Some(_) => {
                        w.stale = true;
                        w.saved = None;
                        Some("The profile changed. Reopen Providers to review it.")
                    }
                    None => {
                        Some("Couldn’t confirm the saved key. Reopen Providers to check again.")
                    }
                };
                if let Some(load) = &mut this.providers.load {
                    load.problem = problem.map(Problem::Said);
                }
                cx.notify();
            });
        }));
    }

    fn visit(&self, view: &WeakEntity<SettingsView>) -> Visit {
        Visit {
            view: view.clone(),
            machine: self.machine.clone(),
            send: Rc::clone(&self.send),
        }
    }
}

impl Visit {
    fn local(&self) -> bool {
        self.machine.is_local() && self.send.daemon.can_setup_monitor()
    }
    fn current<'a>(&self, this: &'a mut SettingsView, cx: &App) -> Option<&'a mut Wizard> {
        let daemon = this.providers_daemon(&self.machine, cx)?;
        if !daemon.is_same_connection(&self.send.daemon) {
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
                    if let Some(summary) = saved.filter(|_| visit.local()) {
                        visit.monitor(address.base, summary, cx).await;
                    }
                }
            }
            visit.update(cx, |w, _, _| {
                w.send.clear();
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
    async fn request<T: 'static>(
        &self,
        cx: &mut AsyncWindowContext,
        label: &'static str,
        lost: T,
        request: impl FnOnce(Sender<T>) -> Intent,
    ) -> Option<T> {
        let (tx, rx) = channel();
        let profile = self.update(cx, |w, _, _| {
            w.form = Some(Form::busy(label));
            w.profile.clone()
        })?;
        let intent = request(tx);
        let changed = matches!(intent, Intent::Save(..) | Intent::SignOut(..));
        let session = Rc::clone(&self.send);
        let run = async move {
            session.run(profile, intent).await;
            rx.await.unwrap_or(lost)
        };
        let result = if changed {
            let pending = self
                .view
                .update(cx, |this, cx| {
                    this.providers.auths.update(cx, |auths, cx| {
                        auths.profile_change(
                            self.machine.clone(),
                            self.send.daemon.clone(),
                            run,
                            cx,
                        )
                    })
                })
                .ok()?;
            pending.await.ok()?
        } else {
            run.await
        };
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
        let answer = rx.await.ok()?;
        if matches!(answer, ChoiceMade::Save(_) | ChoiceMade::Text(_)) {
            let _ = cx.update(|_, cx| crate::view_focus::secret_over(cx));
        }
        Some(answer)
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
                w.checking_store = None;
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
                w.checking_store = None;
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
            w.checking_store = None;
            w.profile = saved.profile;
            if self.local() {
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
            count = match self
                .request(cx, "Discovering models…", Ok(None), Intent::Discover)
                .await?
            {
                Ok(count) => count,
                Err(problem) => {
                    self.recheck(problem, After::Preview, cx).await;
                    return None;
                }
            };
        }
        let mut summary = match count? {
            1 => String::from("Provider saved · 1 model found"),
            n => format!("Provider saved · {n} models found"),
        };
        if saved.unchecked {
            summary.push_str(" · API key not verified");
        }
        if self.local() {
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
