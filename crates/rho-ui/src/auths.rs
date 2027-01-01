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
//! machine connects, and again when the onboarding's Retry asks. An
//! answer from a connection since replaced lands nowhere, though a flow
//! waiting on it still hears how it ended.
//!
//! What comes of a key or a login started here is also sent as an
//! [`AuthsEvent`], for a flow that waits on it, as the onboarding does.
//!
//! A machine runs one login at a time from here: a provider's, an agent's
//! own ([`Auths::sign_in_agent`]), or an MCP server's OAuth sign-in
//! ([`Auths::sign_in_mcp`]), which only a person's request starts. The
//! daemon opens no browser: rho-ui opens the login's page, if it is a web
//! page, when its prompt arrives (or not, after a Cancel made before the
//! login answered, or for an agent's, which has a button for it), and shows
//! the page and any code until the login ends. An MCP sign-in's browser
//! comes back to a listener rho-ui runs on this machine, whose redirect it
//! hands the daemon, so a daemon on another machine signs a server in as
//! one here does. A page can't listen, so its dialog hands over what it
//! hears or is given ([`Auths::complete_mcp`]).

pub(crate) mod agents;
mod bedrock;
pub(crate) use bedrock::AwsSignIns;

use std::collections::{BTreeMap, HashMap};

use gpui_kit::{App, Context, EventEmitter, SharedString, Task};
use rho_ui_core::{
    AuthSummary, BedrockEntry, BedrockSetup, CredentialStoreKind, CredentialStoreStatus, Daemon,
    DaemonError, LoginId, LoginOutcome, LoginPrompt, McpLogin, McpLoginError, McpReturn,
    ModelListRefresh, ProviderChange, ProviderEntry, Runtime, UncheckedKey,
};

use crate::{machines::MachineId, mcp_return};

/// What is known of a list one machine's daemon gives.
#[derive(PartialEq, Eq)]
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

/// What a login signs in to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum LoginOf {
    /// An auth profile.
    Provider(String),
    /// An MCP server, by its identity.
    McpServer(String),
    /// The agent of another runtime than rho's.
    Agent(Runtime),
}

/// What became of the last code handed to an agent's sign-in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum CodeTry {
    /// The agent has it.
    Checking,
    /// It takes another, and why.
    Again(SharedString),
}

/// A login under way on a machine.
pub(crate) struct Login {
    pub(crate) of: LoginOf,
    phase: Phase,
    /// An MCP sign-in's, once it started: hands the daemon what its
    /// listener here receives, until the login ends, which drops it and
    /// stops the listener.
    redirects: Option<Task<()>>,
    /// Whether it signs in to Bedrock, so its end settles what it set.
    to_bedrock: bool,
}

/// How far a login has come.
enum Phase {
    /// `rho/auth/login` hasn't answered. Its prompt may still arrive
    /// first, as the two reach the app by different paths, so whichever
    /// arrives names it. `cancelled` holds a Cancel made meanwhile, sent
    /// once the login has an ID.
    Starting {
        cancelled: bool,
    },
    Started(LoginId),
    /// Told to stop, before it was named or since, so its page is no longer
    /// good: a prompt still on its way is not shown.
    Stopping(LoginId),
    /// What the user must do arrived.
    Prompted {
        id: LoginId,
        prompt: LoginPrompt,
        /// What became of the last code handed to an agent's sign-in.
        code: Option<CodeTry>,
    },
}

impl Login {
    fn new(of: LoginOf) -> Self {
        Self {
            of,
            phase: Phase::Starting { cancelled: false },
            redirects: None,
            to_bedrock: false,
        }
    }

    /// The auth profile it signs in to, if it is a provider's.
    pub(crate) fn auth(&self) -> Option<&str> {
        match &self.of {
            LoginOf::Provider(auth) => Some(auth),
            LoginOf::McpServer(_) | LoginOf::Agent(_) => None,
        }
    }

    /// The MCP server it signs in to, if it is one's.
    pub(crate) fn mcp_server(&self) -> Option<&str> {
        match &self.of {
            LoginOf::McpServer(identity) => Some(identity),
            LoginOf::Provider(_) | LoginOf::Agent(_) => None,
        }
    }

    /// What became of the last code handed to an agent's sign-in.
    pub(crate) fn code(&self) -> Option<&CodeTry> {
        match &self.phase {
            Phase::Prompted { code, .. } => code.as_ref(),
            Phase::Starting { .. } | Phase::Started(_) | Phase::Stopping(_) => None,
        }
    }

    /// What the user must do, once the daemon says.
    pub(crate) fn prompt(&self) -> Option<&LoginPrompt> {
        match &self.phase {
            Phase::Prompted { prompt, .. } => Some(prompt),
            Phase::Starting { .. } | Phase::Started(_) | Phase::Stopping(_) => None,
        }
    }

    /// Whether `login` is this one, by its ID.
    fn is_exactly(&self, login: &LoginId) -> bool {
        match &self.phase {
            Phase::Starting { .. } => false,
            Phase::Started(id) | Phase::Stopping(id) | Phase::Prompted { id, .. } => id == login,
        }
    }

    /// Whether `login` is this one, as far as is known.
    fn is(&self, login: &LoginId) -> bool {
        match &self.phase {
            Phase::Starting { .. } => true,
            Phase::Started(id) | Phase::Stopping(id) | Phase::Prompted { id, .. } => id == login,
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
        answer: Result<(), DaemonError>,
    },
    /// A requested check or change found a reachable store.
    StoreReady { machine: MachineId },
    /// The prompt of `auth`'s login arrived.
    LoginPrompted {
        machine: MachineId,
        auth: String,
        prompt: LoginPrompt,
    },
    /// A login signed in, or didn't start, failed, was cancelled or lost
    /// its connection.
    LoginEnded {
        machine: MachineId,
        of: LoginOf,
        ended: Result<(), Ended>,
    },
    /// The machine's connection is gone, or another took its place.
    Disconnected { machine: MachineId },
}

/// Why a login that didn't sign in ended.
#[derive(Clone, Debug)]
pub(crate) enum Ended {
    /// The user cancelled it.
    Cancelled,
    /// It failed or didn't start, and why.
    Failed(SharedString),
    /// It didn't start, as another client's is under way.
    Busy,
    /// The connection it was on is gone, and it with that.
    Lost,
}

impl Ended {
    /// Why, in words.
    pub(crate) fn message(&self) -> SharedString {
        match self {
            Self::Cancelled => "The sign-in was cancelled.".into(),
            Self::Failed(why) => why.clone(),
            Self::Busy => ANOTHER_UNDER_WAY.into(),
            Self::Lost => "The connection was lost. Try again.".into(),
        }
    }
}

impl From<DaemonError> for Ended {
    fn from(error: DaemonError) -> Self {
        match error {
            DaemonError::LoginBusy(_) => Self::Busy,
            error => Self::Failed(error.to_string().into()),
        }
    }
}

impl From<McpLoginError> for Ended {
    fn from(error: McpLoginError) -> Self {
        if let McpLoginError::Daemon(error) = error {
            return error.into();
        }
        Self::Failed(error.to_string().into())
    }
}

/// Tells whoever waits on login `of` on `machine` how it ended.
fn emit_ended(
    machine: &MachineId,
    of: LoginOf,
    ended: Result<(), Ended>,
    cx: &mut Context<'_, Auths>,
) {
    cx.emit(AuthsEvent::LoginEnded {
        machine: machine.clone(),
        of,
        ended,
    });
}

/// Why a login doesn't start while another is under way.
const ANOTHER_UNDER_WAY: &str =
    "Another sign-in is already under way. Wait for it to end, then retry.";

/// What a daemon answered a login's start with.
enum Begun {
    /// A provider's or an agent's, by its ID.
    Login(LoginId),
    /// An MCP server's, with the listener its browser comes back to.
    Mcp(McpLogin),
}

/// Which request [`Auths::request`] sends.
#[derive(Clone, Copy)]
enum Request {
    SaveKey,
    Logout,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum StoreWrite {
    Check,
    Selection,
    Profile,
}

/// What the last explicit store request couldn't do. A status check
/// neither tries to save a key nor changes the selection.
pub(crate) enum StoreProblem {
    Selection(DaemonError),
    Check {
        /// None when status couldn't establish the effective store's health.
        unreachable: Option<CredentialStoreKind>,
        pending_choice: bool,
    },
}

impl StoreProblem {
    pub(crate) fn pending_choice(&self) -> bool {
        match self {
            Self::Selection(error) => !matches!(
                error,
                DaemonError::StoreUnavailable(_) | DaemonError::StoreOverridden(_)
            ),
            Self::Check { pending_choice, .. } => *pending_choice,
        }
    }
}

/// One connected machine's sign-ins.
struct MachineAuths {
    id: MachineId,
    daemon: Daemon,
    profiles: Profiles,
    credential_revision: u64,
    /// Read as the machine connects, and again on [`Auths::read_providers`].
    providers: Providers,
    store: Option<CredentialStoreStatus>,
    /// Moves on as a choice of store is sent and as it is answered, so a
    /// read begun before either is known to be old.
    store_choices: u64,
    /// A recheck supersedes only the status part of an older profile read.
    store_checks: u64,
    login: Option<Login>,
    /// What is known of the agents' own sign-ins.
    agents: HashMap<Runtime, agents::AgentAuth>,
    /// Profiles with a key save or a sign-out on its way to the daemon.
    busy: Vec<String>,
    notes: BTreeMap<String, Note>,
    /// Bedrock's region and profile, once read; none on a rho without
    /// Bedrock.
    bedrock: Option<BedrockEntry>,
    store_problem: Option<StoreProblem>,
    store_write: Option<StoreWrite>,
}

/// Every connected machine's sign-ins. A machine that isn't connected has
/// none: [`crate::machines::Machines`] says why.
pub(crate) struct Auths {
    machines: Vec<MachineAuths>,
    /// What a sign-in to Bedrock that hasn't succeeded changed in a
    /// machine's config, to put back. It outlives the connection, which the
    /// change may have been lost with.
    unsettled: HashMap<MachineId, ProviderChange>,
    /// How often each machine's AWS login was made from here.
    aws_sign_ins: HashMap<MachineId, AwsSignIns>,
}

impl EventEmitter<AuthsEvent> for Auths {}

impl Auths {
    pub(crate) fn new(cx: &mut Context<'_, Self>) -> Self {
        cx.on_app_quit(Self::put_back_all).detach();
        Self {
            machines: Vec::new(),
            unsettled: HashMap::new(),
            aws_sign_ins: HashMap::new(),
        }
    }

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

    /// Whether a sign-in is under way on any machine.
    pub(crate) fn is_signing_in(&self) -> bool {
        self.machines.iter().any(|entry| entry.login.is_some())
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
    pub(crate) fn store_problem(&self, machine: &MachineId) -> Option<&DaemonError> {
        match self.store_issue(machine)? {
            StoreProblem::Selection(error) => Some(error),
            StoreProblem::Check { .. } => None,
        }
    }

    pub(crate) fn store_issue(&self, machine: &MachineId) -> Option<&StoreProblem> {
        self.entry(machine)?.store_problem.as_ref()
    }

    pub(crate) fn store_request(&self, machine: &MachineId) -> Option<StoreWrite> {
        self.entry(machine)?.store_write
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
                || entry.login.as_ref().and_then(Login::auth) == Some(auth)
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
            credential_revision: 0,
            providers: Providers::Reading,
            store: None,
            store_choices: 0,
            store_checks: 0,
            login: None,
            agents: HashMap::new(),
            busy: Vec::new(),
            notes: BTreeMap::new(),
            bedrock: None,
            store_problem: None,
            store_write: None,
        });
        if self.unsettled.contains_key(machine) {
            self.put_back_lost(machine, cx);
        } else {
            self.refresh(machine, cx);
        }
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
        let Some(at) = self.machines.iter().position(|entry| entry.id == *machine) else {
            return;
        };
        let gone = self.machines.remove(at);
        cx.emit(AuthsEvent::Disconnected {
            machine: machine.clone(),
        });
        // Whoever waits on its login hears it ended.
        if let Some(login) = gone.login {
            emit_ended(machine, login.of, Err(Ended::Lost), cx);
        }
        cx.notify();
    }

    /// A reread may discover an external sign-out with no new connection.
    pub(crate) fn credential_revision(&self, machine: &MachineId) -> Option<u64> {
        self.entry(machine).map(|entry| entry.credential_revision)
    }

    /// A passive read of saved credentials could race a change still in flight.
    pub(crate) fn changing_credentials(&self, machine: &MachineId) -> bool {
        self.entry(machine).is_some_and(|entry| {
            entry.store_write.is_some() || !entry.busy.is_empty() || entry.login.is_some()
        })
    }

    /// Logout uses the effective store when processed. Keep the selector
    /// fixed while a provider write or a store change is in flight.
    pub(crate) fn store_busy(&self, machine: &MachineId) -> bool {
        self.entry(machine)
            .is_some_and(|entry| entry.store_write.is_some())
    }

    /// Keep the selector mounted during its own request so it retains
    /// keyboard focus. A profile write must instead freeze the destination.
    pub(crate) fn changing_profile(&self, machine: &MachineId) -> bool {
        self.entry(machine)
            .is_some_and(|entry| entry.store_write == Some(StoreWrite::Profile))
    }

    /// Once sent, saving or signing out may finish after Settings closes.
    /// Refresh both consumers, but only on the connection that made the change.
    pub(crate) fn profile_change<T: 'static>(
        &mut self,
        machine: MachineId,
        daemon: Daemon,
        write: impl std::future::Future<Output = T> + 'static,
        cx: &mut Context<'_, Self>,
    ) -> futures::channel::oneshot::Receiver<T> {
        let (tx, rx) = futures::channel::oneshot::channel();
        let Some(entry) = self
            .entry_on(&machine, &daemon)
            .filter(|e| e.store_write.is_none())
        else {
            return rx;
        };
        entry.store_write = Some(StoreWrite::Profile);
        cx.notify();
        cx.spawn(async move |this, cx| {
            let answer = write.await;
            let _ = this.update(cx, |this, cx| {
                if let Some(entry) = this.entry_on(&machine, &daemon) {
                    entry.store_write = None;
                    this.refresh(&machine, cx);
                    this.read_providers(&machine, cx);
                }
            });
            let _ = tx.send(answer);
        })
        .detach();
        rx
    }

    /// Reads `machine`'s profiles and credential store afresh. What is
    /// shown stays until they arrive. A choice of store sent or answered
    /// meanwhile drops them, as they may be of the store before it; its
    /// answer reads them again.
    pub(crate) fn refresh(&mut self, machine: &MachineId, cx: &mut Context<'_, Self>) {
        self.read_again(machine, cx).detach();
    }

    /// [`Self::refresh`], for whoever waits on what it finds: whether it was
    /// taken in.
    pub(crate) fn read_again(
        &mut self,
        machine: &MachineId,
        cx: &mut Context<'_, Self>,
    ) -> Task<bool> {
        let Some(entry) = self.entry(machine) else {
            return Task::ready(false);
        };
        let daemon = entry.daemon.clone();
        let choices = entry.store_choices;
        let checks = entry.store_checks;
        let id = machine.clone();
        cx.spawn(async move |this, cx| {
            let profiles = daemon.auths().await;
            let bedrock = bedrock::read(&daemon, &profiles).await;
            let store = daemon.credential_store().await;
            this.update(cx, |this, cx| {
                let unsettled = this.unsettled.get(&id).cloned();
                let Some(entry) = this.entry_on(&id, &daemon) else {
                    return false;
                };
                if entry.store_choices != choices {
                    return false;
                }
                let store = store.ok().filter(|_| {
                    entry.store_checks == checks && entry.store_write != Some(StoreWrite::Check)
                });
                let mut profiles = Profiles::of(profiles);
                match unsettled {
                    None => entry.bedrock = bedrock,
                    Some(change) => bedrock::not_yet(&change, &mut profiles),
                }
                if !matches!(entry.profiles, Profiles::Reading)
                    && (entry.profiles != profiles
                        || store
                            .as_ref()
                            .is_some_and(|s| Some(s) != entry.store.as_ref()))
                {
                    entry.credential_revision += 1;
                }
                entry.profiles = profiles;
                if let Some(store) = store {
                    entry.store = Some(store);
                }
                cx.notify();
                true
            })
            .unwrap_or(false)
        })
    }

    /// Saves `key` for API-key profile `auth` on `machine`; the daemon
    /// trims it. For Bedrock's, `setup` is set first, and put back if the
    /// key isn't saved.
    pub(crate) fn save_key(
        &mut self,
        machine: &MachineId,
        auth: &str,
        key: String,
        setup: Option<BedrockSetup>,
        cx: &mut Context<'_, Self>,
    ) {
        let setting = self.setting(machine, auth, setup, cx);
        self.request(
            machine,
            auth,
            Request::SaveKey,
            cx,
            async move |daemon, auth| {
                let save = async || daemon.save_key(&auth, &key).await;
                match setting {
                    Some(mut setting) => setting.around(save).await,
                    None => save().await,
                }
            },
        );
    }

    /// Signs `machine` out of `auth`, deleting its saved credentials.
    pub(crate) fn logout(&mut self, machine: &MachineId, auth: &str, cx: &mut Context<'_, Self>) {
        // Either of Bedrock's profiles signs both out, and takes away the
        // region a sign-in under way goes by.
        let setting = self.setting(machine, auth, None, cx);
        self.request(
            machine,
            auth,
            Request::Logout,
            cx,
            async move |daemon, auth| {
                let logout = async || daemon.logout(&auth).await.map(|()| None);
                match setting {
                    Some(mut setting) => setting.around(logout).await,
                    None => logout().await,
                }
            },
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
                let Some(entry) = this.entry_on(&id, &daemon) else {
                    return;
                };
                if let Request::SaveKey = request {
                    let answer = answer.as_ref().map(|_| ()).map_err(Clone::clone);
                    cx.emit(AuthsEvent::KeyAnswered {
                        machine: id.clone(),
                        auth: auth.clone(),
                        answer,
                    });
                }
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
    /// tried again. For Bedrock's, `setup` is set first, and put back
    /// unless it signs in; without one it signs in to what is set.
    pub(crate) fn login_to(
        &mut self,
        machine: &MachineId,
        auth: &str,
        setup: Option<BedrockSetup>,
        cx: &mut Context<'_, Self>,
    ) {
        let setting = self.setting(machine, auth, setup, cx);
        let auth = auth.to_owned();
        self.start_login(
            machine,
            LoginOf::Provider(auth.clone()),
            cx,
            async move |daemon| {
                let login = async || daemon.login(&auth).await;
                let started = match setting {
                    // Its end settles what this set.
                    Some(mut setting) => setting.before(login).await,
                    None => login().await,
                };
                started.map(Begun::Login).map_err(Ended::from)
            },
        );
    }

    /// Starts MCP server `identity`'s OAuth sign-in on `machine`, as a
    /// person asked, unless a login is under way there. Its browser comes
    /// back to `back`: a listener here, whose redirects go to the daemon
    /// until the login ends ([`forward_redirects`]), or an address whose
    /// return comes by [`Self::complete_mcp`].
    pub(crate) fn sign_in_mcp(
        &mut self,
        machine: &MachineId,
        identity: &str,
        back: McpReturn,
        cx: &mut Context<'_, Self>,
    ) {
        let identity = identity.to_owned();
        self.start_login(
            machine,
            LoginOf::McpServer(identity.clone()),
            cx,
            async move |daemon| {
                daemon
                    .mcp_login(&identity, back)
                    .await
                    .map(Begun::Mcp)
                    .map_err(Ended::from)
            },
        );
    }

    /// Hands `machine`'s daemon the address `returned` that the browser of
    /// MCP server `identity`'s sign-in came back to, and says whether the
    /// daemon took it. `None`, with nothing sent, for an address that isn't
    /// that sign-in's.
    pub(crate) fn complete_mcp(
        &self,
        machine: &MachineId,
        identity: &str,
        returned: &str,
        cx: &App,
    ) -> Option<Task<bool>> {
        let entry = self.entry(machine)?;
        let login = entry.login.as_ref()?;
        if login.mcp_server() != Some(identity) {
            return None;
        }
        let Phase::Prompted { id, prompt, .. } = &login.phase else {
            return None;
        };
        let returned = mcp_return::of_sign_in(&prompt.url, returned)?;
        let (daemon, id) = (entry.daemon.clone(), id.clone());
        Some(cx.spawn(async move |_| {
            daemon
                .complete_mcp_login(&id, returned.as_str())
                .await
                .is_ok()
        }))
    }

    /// Starts login `of` on `machine` with `begin`, unless a login is under
    /// way there. How it ends is sent as [`AuthsEvent::LoginEnded`].
    fn start_login(
        &mut self,
        machine: &MachineId,
        of: LoginOf,
        cx: &mut Context<'_, Self>,
        begin: impl AsyncFnOnce(Daemon) -> Result<Begun, Ended> + 'static,
    ) {
        let Some(entry) = self.entry_mut(machine) else {
            let why = "Not connected to the machine.";
            emit_ended(machine, of, Err(Ended::Failed(why.into())), cx);
            return;
        };
        if entry.login.is_some() {
            emit_ended(
                machine,
                of,
                Err(Ended::Failed(ANOTHER_UNDER_WAY.into())),
                cx,
            );
            return;
        }
        if let LoginOf::Provider(auth) = &of {
            entry.notes.remove(auth);
        }
        let to_bedrock = matches!(&of, LoginOf::Provider(auth) if entry.is_bedrock(auth));
        entry.login = Some(Login {
            to_bedrock,
            ..Login::new(of.clone())
        });
        let daemon = entry.daemon.clone();
        let id = machine.clone();
        cx.spawn(async move |this, cx| {
            let answer = begin(daemon.clone()).await;
            let _ = this.update(cx, |this, cx| {
                // Started on a connection since replaced, whose daemon
                // cancels what it started: forgetting it said it ended.
                let Some(entry) = this.entry_on(&id, &daemon) else {
                    return;
                };
                let (login, redirects) = match answer {
                    Ok(Begun::Login(login)) => (login, None),
                    Ok(Begun::Mcp(started)) => {
                        let login = started.login.clone();
                        (login, Some(forward_redirects(&daemon, started, cx)))
                    }
                    // As one still ending, which the daemon calls busy: the
                    // user may try again.
                    Err(ended) => {
                        entry.login = None;
                        if let LoginOf::Provider(auth) = &of {
                            let note = Note::Failed(ended.message());
                            entry.notes.insert(auth.clone(), note);
                        }
                        emit_ended(&id, of, Err(ended), cx);
                        cx.notify();
                        return;
                    }
                };
                // Its prompt may have arrived first, by the events' path,
                // and named it; or its end, and closed it.
                if let Some(under_way) = entry.login.as_mut().filter(|it| it.is(&login)) {
                    under_way.redirects = redirects;
                    if let Phase::Starting { cancelled } = under_way.phase {
                        under_way.phase = if cancelled {
                            stop(&daemon, &id, login.clone(), cx);
                            Phase::Stopping(login)
                        } else {
                            Phase::Started(login)
                        };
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
            Phase::Stopping(_) => {}
            Phase::Started(id) | Phase::Prompted { id, .. } => {
                let id = id.clone();
                stop(&entry.daemon, machine, id.clone(), cx);
                // Settings keeps the page a provider's gave until it ends.
                let shown = matches!(login.phase, Phase::Prompted { .. });
                if !shown || matches!(login.of, LoginOf::Agent(_)) {
                    login.phase = Phase::Stopping(id);
                }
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
    /// An agent's opens from its own button: any browser will do. Its next
    /// prompt asks for the code again.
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
            under_way.phase = Phase::Stopping(login);
            return;
        }
        if let Phase::Stopping(_) = under_way.phase {
            return;
        }
        let page = login_page(&prompt).to_owned();
        if let LoginOf::Provider(auth) = &under_way.of {
            cx.emit(AuthsEvent::LoginPrompted {
                machine: machine.clone(),
                auth: auth.clone(),
                prompt: prompt.clone(),
            });
        }
        let code = under_way
            .code()
            .map(|_| CodeTry::Again(prompt.instruction.clone().into()));
        let of_agent = matches!(under_way.of, LoginOf::Agent(_));
        under_way.phase = Phase::Prompted {
            id: login,
            prompt,
            code,
        };
        if opens_in_browser(&page) && !of_agent {
            cx.open_url(&page);
        }
        cx.notify();
    }

    /// `machine`'s login `login` ended, and its daemon then fetched the
    /// model lists `refreshed`.
    pub(crate) fn login_finished(
        &mut self,
        machine: &MachineId,
        login: LoginId,
        outcome: LoginOutcome,
        refreshed: &[ModelListRefresh],
        cx: &mut Context<'_, Self>,
    ) {
        let (result, note) = match outcome {
            LoginOutcome::Succeeded => (Ok(()), bedrock::unlisted(refreshed)),
            LoginOutcome::Failed { message } => {
                let why = SharedString::from(message);
                (Err(Ended::Failed(why.clone())), Some(Note::Failed(why)))
            }
            LoginOutcome::Cancelled => (Err(Ended::Cancelled), None),
            _ => (Err(Ended::Failed("The sign-in ended.".into())), None),
        };
        self.end_login(machine, login, result, note, cx);
    }

    /// Closes `machine`'s login `login`, which ended with `result`, leaving
    /// `note` beside its profile: once what it set is put back, if it
    /// didn't sign in.
    fn end_login(
        &mut self,
        machine: &MachineId,
        login: LoginId,
        result: Result<(), Ended>,
        note: Option<Note>,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(entry) = self.entry(machine) else {
            return;
        };
        if !Self::is_current(entry, &login) {
            return;
        }
        if entry.signs_in_to_bedrock() && self.unsettled.contains_key(machine) {
            if result.is_ok() {
                self.unsettled.remove(machine);
            } else {
                let (machine, daemon) = (machine.clone(), entry.daemon.clone());
                cx.spawn(async move |this, cx| {
                    let back = bedrock::put_back(&this, &daemon, &machine, cx).await;
                    let _ = this.update(cx, |this, cx| {
                        let note = match back {
                            Ok(()) => note,
                            Err(error) => Some(bedrock::left(&error)),
                        };
                        this.close_login(&machine, &login, result, note, cx);
                    });
                })
                .detach();
                return;
            }
        }
        self.close_login(machine, &login, result, note, cx);
    }

    /// [`Self::end_login`], with nothing left to put back.
    fn close_login(
        &mut self,
        machine: &MachineId,
        login: &LoginId,
        result: Result<(), Ended>,
        note: Option<Note>,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(entry) = self.entry_mut(machine) else {
            return;
        };
        let Some(ended) = entry.login.take_if(|under_way| under_way.is(login)) else {
            return;
        };
        if result.is_ok() {
            if let LoginOf::Agent(runtime) = ended.of {
                entry.agents.entry(runtime).or_default().signed_in();
            }
        }
        if let (LoginOf::Provider(auth), Some(note)) = (&ended.of, note) {
            entry.notes.insert(auth.clone(), note);
        }
        if result.is_ok() && ended.to_bedrock {
            self.aws_sign_ins.entry(machine.clone()).or_default().0 += 1;
        }
        if result.is_err() {
            self.check_after(machine, &ended.of, cx);
        }
        emit_ended(machine, ended.of, result, cx);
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
        self.request_store(machine, Some(store), cx);
    }

    /// Recheck status without writing a test secret or changing the selection.
    pub(crate) fn check_store(&mut self, machine: &MachineId, cx: &mut Context<'_, Self>) {
        self.request_store(machine, None, cx);
    }

    fn request_store(
        &mut self,
        machine: &MachineId,
        choice: Option<CredentialStoreKind>,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(entry) = self.entry_mut(machine) else {
            return;
        };
        if entry.store_write.is_some() {
            return;
        }
        entry.store_write = Some(if choice.is_some() {
            entry.store_choices += 1;
            StoreWrite::Selection
        } else {
            StoreWrite::Check
        });
        let daemon = entry.daemon.clone();
        let id = machine.clone();
        cx.spawn(async move |this, cx| {
            let chosen = match choice {
                Some(store) => daemon.choose_store(store).await,
                None => daemon.credential_store().await,
            };
            let _ = this.update(cx, |this, cx| {
                let Some(entry) = this.entry_on(&id, &daemon) else {
                    return;
                };
                entry.store_write = None;
                if choice.is_some() {
                    entry.store_choices += 1;
                } else {
                    entry.store_checks += 1;
                }
                let pending_choice = choice.is_none()
                    && entry
                        .store_problem
                        .as_ref()
                        .is_some_and(StoreProblem::pending_choice);
                let unread = StoreProblem::Check {
                    unreachable: None,
                    pending_choice,
                };
                entry.store_problem = match chosen {
                    Ok(status) => {
                        let effective = daemon.client_store().unwrap_or(status.store);
                        let problem = if effective != status.store
                            || !matches!(
                                effective,
                                CredentialStoreKind::File | CredentialStoreKind::Os
                            ) {
                            Some(unread)
                        } else if status.unreachable.is_some() {
                            Some(StoreProblem::Check {
                                unreachable: Some(effective),
                                pending_choice: pending_choice
                                    && effective == CredentialStoreKind::File,
                            })
                        } else {
                            cx.emit(AuthsEvent::StoreReady {
                                machine: id.clone(),
                            });
                            None
                        };
                        entry.store = Some(status);
                        problem
                    }
                    Err(error) if choice.is_some() => Some(StoreProblem::Selection(error)),
                    Err(_) => Some(unread),
                };
                if choice.is_some() {
                    // A store that couldn't be read may hold credentials.
                    this.refresh(&id, cx);
                }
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
                        let why = Ended::Failed("The sign-in ended.".into());
                        this.end_login(&machine, login, Err(why), None, cx);
                    }
                }
            });
        }
    })
    .detach();
}

/// Hands `daemon` each redirect MCP sign-in `started`'s listener receives,
/// until one signs it in. One the daemon refuses, as a browser tab of an
/// earlier sign-in or another local program might send, leaves the login
/// waiting for the right one; the daemon's time limit ends it otherwise.
/// In a browser, where nothing listens, there is nothing to hand.
fn forward_redirects(daemon: &Daemon, started: McpLogin, cx: &mut Context<'_, Auths>) -> Task<()> {
    #[cfg(target_family = "wasm")]
    {
        let _ = (daemon, started, cx);
        Task::ready(())
    }
    #[cfg(not(target_family = "wasm"))]
    {
        let McpLogin { login, redirects } = started;
        let Some(mut redirects) = redirects else {
            return Task::ready(());
        };
        let daemon = daemon.clone();
        cx.spawn(async move |_, _| {
            while let Some(url) = redirects.next().await {
                if daemon.complete_mcp_login(&login, &url).await.is_ok() {
                    break;
                }
            }
        })
    }
}
