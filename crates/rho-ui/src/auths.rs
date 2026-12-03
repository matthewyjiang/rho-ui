//! Each connected machine's sign-ins: the auth profiles its daemon can run
//! sessions on, whether each is signed in, and the credential store the
//! daemon keeps credentials in. Settings → Providers lists them, and a
//! session whose model is signed out offers its sign-in above the composer
//! ([`crate::sign_in`]); both act through here, so a sign-in made in one
//! shows in the other. Providers also reaches each machine's daemon
//! through here, as to refresh its model lists.
//!
//! Nothing pushes changes to the profiles. They are read when the machine
//! connects, after every change made here, when Providers opens, and when a
//! session's turn fails, as one does after a sign-out elsewhere. The
//! providers the onboarding offers (`rho/provider/list`) are read as the
//! machine connects, and again when the onboarding's Try again asks. An
//! answer from a connection since replaced lands nowhere, though a flow
//! waiting on it still hears how it ended.
//!
//! What comes of a key or a login started here is also sent as an
//! [`AuthsEvent`], for a flow that waits on it, as the onboarding does.
//!
//! A machine runs one login at a time from here. The daemon opens no
//! browser: rho-ui opens the login's page, if it is a web page, when its
//! prompt arrives (or not, after a Cancel made before the login answered), and
//! shows the page and any code until the login ends.

use std::collections::BTreeMap;

use gpui_kit::{Context, EventEmitter, SharedString};
use rho_ui_core::{
    AuthSummary, CredentialStoreKind, CredentialStoreStatus, Daemon, DaemonError, LoginId,
    LoginOutcome, LoginPrompt, ProviderEntry, UncheckedKey,
};

use crate::machines::MachineId;

/// What is known of a list one machine's daemon gives.
pub(crate) enum Read<T> {
    /// Being read.
    Reading,
    Ready(T),
    /// Couldn't be read, in the daemon's words, as from a rho too old to
    /// give it.
    Failed(SharedString),
}

impl<T> Read<T> {
    fn of(read: Result<T, DaemonError>) -> Self {
        match read {
            Ok(list) => Self::Ready(list),
            Err(error) => Self::Failed(error.to_string().into()),
        }
    }
}

/// One machine's auth profiles.
pub(crate) type Profiles = Read<Vec<AuthSummary>>;

/// The providers one machine's setup offers ([`Daemon::providers`]).
pub(crate) type Providers = Read<Vec<ProviderEntry>>;

/// A login under way on a machine.
pub(crate) struct Login {
    /// The auth profile it signs in to.
    pub(crate) auth: String,
    phase: Phase,
}

/// How far a login has come.
enum Phase {
    /// `rho/auth/login` hasn't answered. Its prompt may still arrive
    /// first, as the two reach the app by different paths; a login has
    /// one prompt, so whichever arrives names it. `cancelled` holds a
    /// Cancel made meanwhile, sent once the login has an ID.
    Starting {
        cancelled: bool,
    },
    Started(LoginId),
    /// What the user must do arrived.
    Prompted(LoginId, LoginPrompt),
}

impl Login {
    /// What the user must do, once the daemon says.
    pub(crate) fn prompt(&self) -> Option<&LoginPrompt> {
        match &self.phase {
            Phase::Prompted(_, prompt) => Some(prompt),
            Phase::Starting { .. } | Phase::Started(_) => None,
        }
    }

    /// Whether `login` is this one, by its ID.
    fn is_exactly(&self, login: &LoginId) -> bool {
        match &self.phase {
            Phase::Starting { .. } => false,
            Phase::Started(id) | Phase::Prompted(id, _) => id == login,
        }
    }

    /// Whether `login` is this one, as far as is known.
    fn is(&self, login: &LoginId) -> bool {
        match &self.phase {
            Phase::Starting { .. } => true,
            Phase::Started(id) | Phase::Prompted(id, _) => id == login,
        }
    }
}

/// The page a login's prompt opens: the one with its code filled in, when
/// the provider gives one.
pub(crate) fn login_page(prompt: &LoginPrompt) -> &str {
    prompt.url_with_code.as_deref().unwrap_or(&prompt.url)
}

/// Whether rho-ui opens `url` in the browser itself: only a web page. A
/// remote daemon names the page, and a `file:` or other URL could make
/// the desktop do more than show a sign-in.
pub(crate) fn opens_in_browser(url: &str) -> bool {
    url.starts_with("https://")
}

/// What came of the user's last request for a profile, shown beside it
/// until their next one.
#[derive(Clone)]
pub(crate) enum Note {
    /// It didn't land, and why.
    Failed(SharedString),
    /// A key saved that the provider couldn't check, and why.
    Unchecked(SharedString),
}

/// What came of a request made here, for whoever waits on it.
#[derive(Clone, Debug)]
pub(crate) enum AuthsEvent {
    /// A key for `auth` saved, though perhaps unchecked, or didn't.
    KeyAnswered {
        machine: MachineId,
        auth: String,
        answer: Result<(), SharedString>,
    },
    /// The prompt of `auth`'s login arrived.
    LoginPrompted {
        machine: MachineId,
        auth: String,
        prompt: LoginPrompt,
    },
    /// `auth`'s login signed in, or didn't start, failed or was
    /// cancelled.
    LoginEnded {
        machine: MachineId,
        auth: String,
        ended: Result<(), SharedString>,
    },
}

/// Which request [`Auths::request`] sends.
#[derive(Clone, Copy)]
enum Request {
    SaveKey,
    Logout,
}

/// One connected machine's sign-ins.
struct MachineAuths {
    id: MachineId,
    daemon: Daemon,
    profiles: Profiles,
    /// Read as the machine connects, and again on [`Auths::read_providers`].
    providers: Providers,
    store: Option<CredentialStoreStatus>,
    login: Option<Login>,
    /// Profiles with a key save or a sign-out on its way to the daemon.
    busy: Vec<String>,
    notes: BTreeMap<String, Note>,
    /// Why the last change of credential store didn't land.
    store_problem: Option<SharedString>,
}

/// Every connected machine's sign-ins. A machine that isn't connected has
/// none: [`crate::machines::Machines`] says why.
#[derive(Default)]
pub(crate) struct Auths {
    machines: Vec<MachineAuths>,
}

impl EventEmitter<AuthsEvent> for Auths {}

impl Auths {
    fn entry(&self, machine: &MachineId) -> Option<&MachineAuths> {
        self.machines.iter().find(|entry| entry.id == *machine)
    }

    fn entry_mut(&mut self, machine: &MachineId) -> Option<&mut MachineAuths> {
        self.machines.iter_mut().find(|entry| entry.id == *machine)
    }

    /// `machine`'s sign-ins while `daemon` is still its connection, for an
    /// answer to land in: one from a connection since replaced lands
    /// nowhere.
    fn entry_on(&mut self, machine: &MachineId, daemon: &Daemon) -> Option<&mut MachineAuths> {
        self.entry_mut(machine)
            .filter(|entry| entry.daemon.is_same_connection(daemon))
    }

    /// `machine`'s auth profiles, while it is connected.
    pub(crate) fn profiles(&self, machine: &MachineId) -> Option<&Profiles> {
        self.entry(machine).map(|entry| &entry.profiles)
    }

    /// The providers `machine`'s setup offers, while it is connected.
    pub(crate) fn providers(&self, machine: &MachineId) -> Option<&Providers> {
        self.entry(machine).map(|entry| &entry.providers)
    }

    /// Auth profile `auth` on `machine`, once listed.
    pub(crate) fn profile(&self, machine: &MachineId, auth: &str) -> Option<&AuthSummary> {
        match self.profiles(machine)? {
            Profiles::Ready(profiles) => profiles.iter().find(|profile| profile.auth == auth),
            Profiles::Reading | Profiles::Failed(_) => None,
        }
    }

    /// The credential store `machine`'s daemon writes, once read.
    pub(crate) fn store(&self, machine: &MachineId) -> Option<&CredentialStoreStatus> {
        self.entry(machine)?.store.as_ref()
    }

    /// Why the last change of `machine`'s credential store didn't land.
    pub(crate) fn store_problem(&self, machine: &MachineId) -> Option<&SharedString> {
        self.entry(machine)?.store_problem.as_ref()
    }

    /// The login under way on `machine`, if any.
    pub(crate) fn login(&self, machine: &MachineId) -> Option<&Login> {
        self.entry(machine)?.login.as_ref()
    }

    /// Whether a request for `auth` on `machine` is on its way: a key, a
    /// sign-out, or its login.
    pub(crate) fn is_busy(&self, machine: &MachineId, auth: &str) -> bool {
        self.entry(machine).is_some_and(|entry| {
            entry.busy.iter().any(|busy| busy == auth)
                || entry.login.as_ref().is_some_and(|login| login.auth == auth)
        })
    }

    /// What came of the user's last request for `auth` on `machine`.
    pub(crate) fn note(&self, machine: &MachineId, auth: &str) -> Option<&Note> {
        self.entry(machine)?.notes.get(auth)
    }

    /// Forgets what came of the last request for `auth` on `machine`.
    pub(crate) fn dismiss(&mut self, machine: &MachineId, auth: &str, cx: &mut Context<'_, Self>) {
        if let Some(entry) = self.entry_mut(machine) {
            if entry.notes.remove(auth).is_some() {
                cx.notify();
            }
        }
    }

    /// `machine` connected to `daemon`: reads its sign-ins, which replace
    /// any from an earlier connection.
    pub(crate) fn connected(
        &mut self,
        machine: &MachineId,
        daemon: Daemon,
        cx: &mut Context<'_, Self>,
    ) {
        self.forget(machine, cx);
        self.machines.push(MachineAuths {
            id: machine.clone(),
            daemon,
            profiles: Profiles::Reading,
            providers: Providers::Reading,
            store: None,
            login: None,
            busy: Vec::new(),
            notes: BTreeMap::new(),
            store_problem: None,
        });
        self.refresh(machine, cx);
        self.read_providers(machine, cx);
    }

    /// Reads the providers `machine`'s setup offers: rho's, and the custom
    /// providers of its config.
    pub(crate) fn read_providers(&mut self, machine: &MachineId, cx: &mut Context<'_, Self>) {
        let Some(entry) = self.entry_mut(machine) else {
            return;
        };
        entry.providers = Providers::Reading;
        let daemon = entry.daemon.clone();
        let id = machine.clone();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let providers = daemon.providers().await;
            let _ = this.update(cx, |this, cx| {
                if let Some(entry) = this.entry_on(&id, &daemon) {
                    entry.providers = Providers::of(providers);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// `machine`'s connection is gone, or the machine is. Its daemon
    /// cancels a login the connection started.
    pub(crate) fn forget(&mut self, machine: &MachineId, cx: &mut Context<'_, Self>) {
        let before = self.machines.len();
        self.machines.retain(|entry| entry.id != *machine);
        if self.machines.len() != before {
            cx.notify();
        }
    }

    /// Reads `machine`'s profiles and credential store afresh. What is
    /// shown stays until they arrive.
    pub(crate) fn refresh(&mut self, machine: &MachineId, cx: &mut Context<'_, Self>) {
        let Some(entry) = self.entry(machine) else {
            return;
        };
        let daemon = entry.daemon.clone();
        let id = machine.clone();
        cx.spawn(async move |this, cx| {
            let profiles = daemon.auths().await;
            let store = daemon.credential_store().await;
            let _ = this.update(cx, |this, cx| {
                let Some(entry) = this.entry_on(&id, &daemon) else {
                    return;
                };
                entry.profiles = Profiles::of(profiles);
                if let Ok(store) = store {
                    entry.store = Some(store);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Saves `key` for API-key profile `auth` on `machine`; the daemon
    /// trims it.
    pub(crate) fn save_key(
        &mut self,
        machine: &MachineId,
        auth: &str,
        key: String,
        cx: &mut Context<'_, Self>,
    ) {
        self.request(
            machine,
            auth,
            Request::SaveKey,
            cx,
            async move |daemon, auth| daemon.save_key(&auth, &key).await,
        );
    }

    /// Signs `machine` out of `auth`, deleting its saved credentials.
    pub(crate) fn logout(&mut self, machine: &MachineId, auth: &str, cx: &mut Context<'_, Self>) {
        self.request(
            machine,
            auth,
            Request::Logout,
            cx,
            async move |daemon, auth| daemon.logout(&auth).await.map(|()| None),
        );
    }

    /// Sends `send` for `auth` on `machine`, unless one for it is on its
    /// way, then reads the profiles again. It answers with why a saved key
    /// went unchecked, if it did.
    fn request(
        &mut self,
        machine: &MachineId,
        auth: &str,
        request: Request,
        cx: &mut Context<'_, Self>,
        send: impl AsyncFnOnce(Daemon, String) -> Result<Option<UncheckedKey>, DaemonError> + 'static,
    ) {
        if self.is_busy(machine, auth) {
            return;
        }
        let Some(entry) = self.entry_mut(machine) else {
            return;
        };
        entry.busy.push(auth.to_owned());
        entry.notes.remove(auth);
        let daemon = entry.daemon.clone();
        let (id, auth) = (machine.clone(), auth.to_owned());
        cx.spawn(async move |this, cx| {
            let answer = send(daemon.clone(), auth.clone()).await;
            let _ = this.update(cx, |this, cx| {
                // Whoever waits on the save hears its answer, even from a
                // connection since replaced; only the current one's lands.
                if let Request::SaveKey = request {
                    let answer = match &answer {
                        Ok(_) => Ok(()),
                        Err(error) => Err(error.to_string().into()),
                    };
                    cx.emit(AuthsEvent::KeyAnswered {
                        machine: id.clone(),
                        auth: auth.clone(),
                        answer,
                    });
                }
                let Some(entry) = this.entry_on(&id, &daemon) else {
                    return;
                };
                entry.busy.retain(|busy| *busy != auth);
                let note = match answer {
                    Ok(None) => None,
                    Ok(Some(unchecked)) => Some(Note::Unchecked(
                        format!(
                            "Saved, though the provider couldn't check it: {}",
                            unchecked.message
                        )
                        .into(),
                    )),
                    Err(error) => Some(Note::Failed(error.to_string().into())),
                };
                if let Some(note) = note {
                    entry.notes.insert(auth, note);
                }
                this.refresh(&id, cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Starts `auth`'s login on `machine`, unless one is under way there,
    /// as one cancelled still is until it ends: that ends this one, to be
    /// tried again.
    pub(crate) fn login_to(&mut self, machine: &MachineId, auth: &str, cx: &mut Context<'_, Self>) {
        let Some(entry) = self.entry_mut(machine) else {
            return;
        };
        if entry.login.is_some() {
            cx.emit(AuthsEvent::LoginEnded {
                machine: machine.clone(),
                auth: auth.to_owned(),
                ended: Err("The last sign-in is still ending. Try again.".into()),
            });
            return;
        }
        entry.notes.remove(auth);
        entry.login = Some(Login {
            auth: auth.to_owned(),
            phase: Phase::Starting { cancelled: false },
        });
        let daemon = entry.daemon.clone();
        let (id, auth) = (machine.clone(), auth.to_owned());
        cx.spawn(async move |this, cx| {
            let started = daemon.login(&auth).await;
            let _ = this.update(cx, |this, cx| {
                let Some(entry) = this.entry_on(&id, &daemon) else {
                    // Started on a connection since replaced, whose daemon
                    // cancels what it started: whoever waits hears it ended.
                    cx.emit(AuthsEvent::LoginEnded {
                        machine: id.clone(),
                        auth,
                        ended: Err("The connection was lost. Try again.".into()),
                    });
                    return;
                };
                match started {
                    // Its prompt may have arrived first and named it, or its
                    // end, and closed it.
                    Ok(login) => {
                        if let Some(under_way) = entry.login.as_mut() {
                            if let Phase::Starting { cancelled } = under_way.phase {
                                if cancelled {
                                    stop(&entry.daemon, &id, login.clone(), cx);
                                }
                                under_way.phase = Phase::Started(login);
                            }
                        }
                    }
                    // As one still ending, which the daemon calls busy: the
                    // user may try again.
                    Err(error) => {
                        entry.login = None;
                        let why = SharedString::from(error.to_string());
                        entry.notes.insert(auth.clone(), Note::Failed(why.clone()));
                        cx.emit(AuthsEvent::LoginEnded {
                            machine: id.clone(),
                            auth,
                            ended: Err(why),
                        });
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Stops the login under way on `machine`.
    pub(crate) fn cancel_login(&mut self, machine: &MachineId, cx: &mut Context<'_, Self>) {
        let Some(entry) = self.entry_mut(machine) else {
            return;
        };
        let Some(login) = entry.login.as_mut() else {
            return;
        };
        match &mut login.phase {
            // Sent once it has an ID.
            Phase::Starting { cancelled } => *cancelled = true,
            Phase::Started(id) | Phase::Prompted(id, _) => {
                stop(&entry.daemon, machine, id.clone(), cx);
            }
        }
    }

    /// Whether `login` is the one under way on `entry`, as far as is known.
    fn is_current(entry: &MachineAuths, login: &LoginId) -> bool {
        entry
            .login
            .as_ref()
            .is_some_and(|under_way| under_way.is(login))
    }

    /// The prompt of `machine`'s login `login` arrived: shows it, and
    /// opens its page, if it is a web page and the user hasn't cancelled.
    pub(crate) fn login_prompt(
        &mut self,
        machine: &MachineId,
        login: LoginId,
        prompt: LoginPrompt,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(entry) = self.entry_mut(machine) else {
            return;
        };
        if !Self::is_current(entry, &login) {
            return;
        }
        let Some(under_way) = entry.login.as_mut() else {
            return;
        };
        if let Phase::Starting { cancelled: true } = under_way.phase {
            // Named only now, so stopped only now.
            stop(&entry.daemon, machine, login.clone(), cx);
            under_way.phase = Phase::Started(login);
            return;
        }
        let page = login_page(&prompt).to_owned();
        cx.emit(AuthsEvent::LoginPrompted {
            machine: machine.clone(),
            auth: under_way.auth.clone(),
            prompt: prompt.clone(),
        });
        under_way.phase = Phase::Prompted(login, prompt);
        if opens_in_browser(&page) {
            cx.open_url(&page);
        }
        cx.notify();
    }

    /// `machine`'s login `login` ended.
    pub(crate) fn login_finished(
        &mut self,
        machine: &MachineId,
        login: &LoginId,
        outcome: LoginOutcome,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(entry) = self.entry_mut(machine) else {
            return;
        };
        if !Self::is_current(entry, login) {
            return;
        }
        let Some(ended) = entry.login.take() else {
            return;
        };
        let result = match outcome {
            LoginOutcome::Succeeded => Ok(()),
            LoginOutcome::Failed { message } => {
                let why = SharedString::from(message);
                entry
                    .notes
                    .insert(ended.auth.clone(), Note::Failed(why.clone()));
                Err(why)
            }
            LoginOutcome::Cancelled => Err("The sign-in was cancelled.".into()),
            _ => Err("The sign-in ended.".into()),
        };
        cx.emit(AuthsEvent::LoginEnded {
            machine: machine.clone(),
            auth: ended.auth,
            ended: result,
        });
        self.refresh(machine, cx);
        cx.notify();
    }

    /// `machine`'s daemon, while it is connected, for a request the
    /// Providers page makes of it beyond sign-ins, as refreshing its model
    /// lists.
    pub(crate) fn daemon(&self, machine: &MachineId) -> Option<Daemon> {
        Some(self.entry(machine)?.daemon.clone())
    }

    /// Keeps `machine`'s credentials in `store` from now on.
    pub(crate) fn choose_store(
        &mut self,
        machine: &MachineId,
        store: CredentialStoreKind,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(entry) = self.entry_mut(machine) else {
            return;
        };
        entry.store_problem = None;
        let daemon = entry.daemon.clone();
        let id = machine.clone();
        cx.spawn(async move |this, cx| {
            let chosen = daemon.choose_store(store).await;
            let _ = this.update(cx, |this, cx| {
                let Some(entry) = this.entry_on(&id, &daemon) else {
                    return;
                };
                match chosen {
                    Ok(status) => entry.store = Some(status),
                    Err(error) => entry.store_problem = Some(error.to_string().into()),
                }
                // A store that couldn't be read may hold credentials.
                this.refresh(&id, cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

/// Asks `machine`'s `daemon` to stop login `login`. Its end follows, and
/// closes it. A stop the daemon refuses finds the login over already, or
/// the connection gone, so it closes the login itself, while that
/// connection is still the machine's: one whose end went unheard doesn't
/// hold the machine's next.
fn stop(daemon: &Daemon, machine: &MachineId, login: LoginId, cx: &mut Context<'_, Auths>) {
    let daemon = daemon.clone();
    let machine = machine.clone();
    cx.spawn(async move |this, cx| {
        if daemon.cancel_login(&login).await.is_err() {
            let _ = this.update(cx, |this, cx| {
                if let Some(entry) = this.entry_on(&machine, &daemon) {
                    // Not one started since, still unnamed.
                    if entry.login.as_ref().is_some_and(|l| l.is_exactly(&login)) {
                        let ended = entry.login.take().map(|login| login.auth);
                        if let Some(auth) = ended {
                            cx.emit(AuthsEvent::LoginEnded {
                                machine: machine.clone(),
                                auth,
                                ended: Err("The sign-in ended.".into()),
                            });
                        }
                        this.refresh(&machine, cx);
                        cx.notify();
                    }
                }
            });
        }
    })
    .detach();
}
