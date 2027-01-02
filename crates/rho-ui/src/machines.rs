//! The machines rho-ui reaches: this one, whose daemon follows the rho home,
//! and the remote machines the settings list, each reached over ssh or over
//! its daemon's WebSocket bridge ([`Reach`]); from a browser, by the server
//! ([`PageServer`]). Every session, project and folder belongs to one machine, so
//! the sidebar lists the sessions of all of them side by side, each
//! labelled with its machine.

use std::{collections::HashMap, time::Duration};

#[cfg(not(target_family = "wasm"))]
use futures::future::{BoxFuture, FutureExt as _, Shared};
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{h_flex, ActiveTheme as _, Icon, Sizable as _, Theme};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, App, Div, Entity, EventEmitter, Global, Hsla, InteractiveElement as _, ParentElement as _,
    Rems, SharedString, StatefulInteractiveElement as _, Styled as _, WindowVisibility,
};
#[cfg(not(target_family = "wasm"))]
use gpui_kit::{AppContext as _, Task};
#[cfg(any(target_family = "wasm", test))]
use rho_ui_core::ServerTarget;
use rho_ui_core::{
    presentation, BridgeAddress, BridgeRefusal, ConnectionFailure, DaemonIdentity, DaemonTarget,
    KeepsOrder, KeychainError, LocalNetwork, RestartCost, RhoInstall, ServiceState,
};
#[cfg(not(target_family = "wasm"))]
use rho_ui_core::{BridgeRoute, BridgeTarget, Keychain, SshTarget, TokenAccount};
use web_time::{Instant, SystemTime};

use crate::{machine_icon::MachineIcon, settings::Settings, workspaces::reads_here};

pub(crate) use rho_ui_core::{MachineId, Place, SessionKey, LOCAL};

mod add;
#[cfg(not(target_family = "wasm"))]
mod client_id;
mod end_key;
pub(crate) mod fit;
pub(crate) mod held;
mod joins;
mod link_all;
mod links;
mod page;
mod presence;
mod setup;
pub(crate) mod token;
mod work;
pub(crate) use add::{AddError, Verified};
#[cfg(not(target_family = "wasm"))]
pub(crate) use client_id::ClientId;
pub(crate) use end_key::{
    end_key, end_replaced, key_after_removal, key_stays, listed_already, tell_key_stays,
    why_unused, Unused,
};
pub(crate) use fit::Fit;
pub(crate) use joins::{JoinIssue, JoinStore, JoinToast, ViaJoin};
pub(crate) use link_all::{link_problem, listen_notes, Links, Peer, Step, Via};
pub(crate) use page::PageServer;
pub(crate) use presence::{moon, KnownDaemons, Presence};
pub(crate) use setup::{sign_ins, Copied, Phase, Setup, Setups, SignIn};
pub(crate) use work::MachineWork;

/// Why `id` can't name a remote machine in the settings file.
pub(crate) fn id_problem(id: &str) -> Option<&'static str> {
    if id.is_empty() || id == LOCAL || id.starts_with('-') {
        Some("not a machine's ID")
    } else if id.contains(|c: char| c.is_whitespace() || c == '=') {
        Some("an ID has no spaces or =")
    } else {
        None
    }
}

/// A machine rho-ui connects to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Machine {
    pub(crate) id: MachineId,
    /// What the sidebar calls it, as set in the settings.
    pub(crate) label: SharedString,
    /// What shows beside its label: the one chosen, else its default.
    pub(crate) icon: MachineIcon,
    pub(crate) target: DaemonTarget,
    /// Its `rho` program, to check for updates, install or update; `None`
    /// for a daemon reached at a socket or a bridge alone, whose rho isn't
    /// rho-ui's to run.
    pub(crate) rho: Option<RhoInstall>,
    /// Where projects are cloned on it, as set in the settings: absolute,
    /// or from its home directory. Empty means `$RHO_HOME/projects`, as
    /// that machine sees it; see [`crate::cloning`].
    pub(crate) clone_folder: SharedString,
}

/// A remote machine as the settings file lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RemoteMachine {
    /// Its ID, which stays as its address changes.
    pub(crate) id: MachineId,
    /// How rho-ui reaches it.
    pub(crate) reach: Reach,
    /// What the sidebar calls it; its host when empty.
    pub(crate) label: String,
    /// See [`Machine::clone_folder`].
    pub(crate) clone_folder: String,
    /// The icon chosen for it; `None` shows [`MachineIcon::default_for`]
    /// it.
    pub(crate) icon: Option<MachineIcon>,
}

/// How rho-ui reaches a remote machine's daemon.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Reach {
    /// Over ssh, which runs `rho` there to start the daemon.
    Ssh {
        /// Any destination `ssh` accepts, such as a host in `~/.ssh/config`.
        host: String,
        /// The `rho` program there. A non-interactive ssh session may lack
        /// the `PATH` a terminal has, so this can be an absolute or `~/`
        /// path.
        rho: String,
    },
    /// Over its daemon's WebSocket bridge (`rho daemon serve --http`),
    /// with a token the keychain keeps ([`rho_ui_core::TokenAccount`]).
    Bridge {
        address: BridgeAddress,
        /// The private networks, not loopback or Tailscale, the user
        /// trusts `ws://` to cross to it ([`BridgeRefusal::Untrusted`]).
        /// Changing the address's host forgets them.
        trusted: Vec<LocalNetwork>,
    },
}

impl Reach {
    /// The host it is reached at, without a bridge's port.
    pub(crate) fn host(&self) -> String {
        match self {
            Self::Ssh { host, .. } => host.clone(),
            Self::Bridge { address, .. } => address.host(),
        }
    }

    /// Where it is reached: at the ssh host or the bridge's address.
    pub(crate) fn address(&self) -> &str {
        match self {
            Self::Ssh { host, .. } => host,
            Self::Bridge { address, .. } => address.as_str(),
        }
    }
}

/// The program a remote machine runs when none is set.
pub(crate) const DEFAULT_REMOTE_RHO: &str = "rho";

impl RemoteMachine {
    /// The machine reached over ssh at `host`, which is its ID too.
    pub(crate) fn new(host: &str) -> Self {
        Self::with_reach(
            MachineId::remote(host),
            Reach::Ssh {
                host: host.to_owned(),
                rho: DEFAULT_REMOTE_RHO.to_owned(),
            },
        )
    }

    /// The machine `id` reached over its bridge at `address`, with `ws://`
    /// crossing the `trusted` private networks.
    pub(crate) fn bridge(
        id: MachineId,
        address: BridgeAddress,
        trusted: Vec<LocalNetwork>,
    ) -> Self {
        Self::with_reach(id, Reach::Bridge { address, trusted })
    }

    fn with_reach(id: MachineId, reach: Reach) -> Self {
        Self {
            id,
            reach,
            label: String::new(),
            clone_folder: String::new(),
            icon: None,
        }
    }

    pub(crate) fn id(&self) -> MachineId {
        self.id.clone()
    }

    /// Its bridge's address, if it is reached over one.
    pub(crate) fn bridge_address(&self) -> Option<&BridgeAddress> {
        match &self.reach {
            Reach::Bridge { address, .. } => Some(address),
            Reach::Ssh { .. } => None,
        }
    }

    /// What the keychain keeps its token as, if it is reached over a bridge.
    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn token_account(&self) -> Option<TokenAccount> {
        Some(self.id.token_account(self.bridge_address()?))
    }

    /// The host it is reached at: its ssh destination, or its bridge's.
    pub(crate) fn host(&self) -> String {
        self.reach.host()
    }

    /// The label to show: the one set, else the host.
    pub(crate) fn shown_label(&self) -> String {
        if self.label.is_empty() {
            self.host()
        } else {
            self.label.clone()
        }
    }

    /// Reaches it at bridge `address` from now on. Moving to another host
    /// forgets the networks trusted to reach it.
    pub(crate) fn set_address(&mut self, address: BridgeAddress) {
        if let Reach::Bridge {
            address: was,
            trusted,
        } = &mut self.reach
        {
            if was.host() != address.host() {
                trusted.clear();
            }
            *was = address;
        }
    }
}

/// Why a host can't name a machine reached over ssh: `ssh` would read it
/// as something else, or the settings file couldn't keep it.
pub(crate) fn host_problem(host: &str) -> Option<&'static str> {
    if host.is_empty() {
        Some("Enter the SSH host.")
    } else if host == LOCAL {
        Some("\"local\" is taken.")
    } else if host.starts_with('-') || host.contains(|c: char| c.is_whitespace() || c == '=') {
        Some("An SSH host has no spaces or =, and doesn't start with -.")
    } else {
        None
    }
}

/// How rho-ui reaches a machine: its daemon, and its `rho` program apart
/// from the daemon.
#[derive(Clone, Debug)]
pub(crate) struct Targets {
    pub(crate) daemon: DaemonTarget,
    /// See [`Machine::rho`].
    pub(crate) rho: Option<RhoInstall>,
}

#[cfg(not(target_family = "wasm"))]
impl RemoteMachine {
    /// How the desktop app reaches it: over ssh, or over its bridge with
    /// the token `keychain` keeps.
    pub(crate) fn targets(&self, keychain: &Keychain) -> Targets {
        match &self.reach {
            Reach::Ssh { host, rho } => {
                let target = SshTarget::new(host.clone()).with_rho(rho.clone());
                Targets {
                    daemon: DaemonTarget::Ssh(target.clone()),
                    rho: Some(RhoInstall::Ssh(target)),
                }
            }
            Reach::Bridge { address, trusted } => {
                let route = BridgeRoute::new(address.clone()).trusting(trusted.clone());
                let target = BridgeTarget::new(route, &self.id, keychain.clone());
                Targets {
                    daemon: DaemonTarget::Bridge(target),
                    rho: None,
                }
            }
        }
    }
}

/// This machine's hostname, up to its first dot, as rho names a machine:
/// what a bridge calls this device when it pairs with it.
#[cfg(not(target_family = "wasm"))]
pub(crate) fn hostname() -> String {
    let name = gethostname::gethostname().to_string_lossy().into_owned();
    name.split('.').next().unwrap_or_default().to_owned()
}

/// Where the bridge machines' tokens are kept ([`crate::app::LaunchConfig`]),
/// for the views that keep or forget one. Its calls run off the UI thread,
/// one after another in the order asked, so a token kept for a machine
/// added again isn't then forgotten for the one removed before it.
#[cfg(not(target_family = "wasm"))]
pub(crate) struct AppKeychain {
    keychain: Keychain,
    /// Ends once every call asked so far has.
    last: std::cell::RefCell<Shared<BoxFuture<'static, ()>>>,
}

#[cfg(not(target_family = "wasm"))]
impl gpui_kit::Global for AppKeychain {}

#[cfg(not(target_family = "wasm"))]
impl AppKeychain {
    pub(crate) fn new(keychain: Keychain) -> Self {
        Self {
            keychain,
            last: std::cell::RefCell::new(futures::future::ready(()).boxed().shared()),
        }
    }

    /// Runs `call` on the app's keychain once every call asked before it
    /// has ended.
    pub(crate) fn run<T: Send + 'static>(
        cx: &App,
        call: impl FnOnce(&Keychain) -> T + Send + 'static,
    ) -> Task<T> {
        let this = cx.global::<Self>();
        let before = this.last.borrow().clone();
        let keychain = this.keychain.clone();
        // Dropped as `call` ends, or with the task if it never runs.
        let (ending, ended) = futures::channel::oneshot::channel::<()>();
        let earlier = before.clone();
        let task = cx.background_spawn(async move {
            before.await;
            let result = call(&keychain);
            drop(ending);
            result
        });
        // For those before it too: a call dropped as it waits ends before them.
        let ended = earlier.then(|()| ended.map(|_| ()));
        *this.last.borrow_mut() = ended.boxed().shared();
        task
    }

    /// Has the calls asked from now on wait until the sender is dropped.
    #[cfg(test)]
    pub(crate) fn hold(cx: &App) -> futures::channel::oneshot::Sender<()> {
        let (held, let_go) = futures::channel::oneshot::channel();
        *cx.global::<Self>().last.borrow_mut() = let_go.map(|_| ()).boxed().shared();
        held
    }
}

#[cfg(any(target_family = "wasm", test))]
impl RemoteMachine {
    /// How a browser reaches it: through `server`, which reaches it over
    /// ssh, or over its bridge with the token its keychain keeps, as the
    /// desktop app on the server's machine would.
    pub(crate) fn server_targets(&self, server: &ServerTarget) -> Targets {
        match &self.reach {
            Reach::Ssh { host, rho } => {
                let target = server.clone().with_machine(host.clone());
                let target = target.with_rho(rho.clone());
                Targets {
                    daemon: DaemonTarget::Server(target.clone()),
                    rho: Some(RhoInstall::Server(target)),
                }
            }
            Reach::Bridge { address, trusted } => {
                let reached = (address.clone(), trusted.clone());
                Targets {
                    daemon: DaemonTarget::Linked(server.linked(self.id.clone(), reached)),
                    rho: None,
                }
            }
        }
    }
}

/// What a connected daemon serves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Serves {
    /// Sessions, and the host calls a machine's files, folders, diffs and
    /// pull requests are read through.
    Host,
    /// Sessions only: an older rho.
    SessionsOnly,
}

impl Serves {
    pub(crate) fn of(info: &rho_ui_core::DaemonInfo) -> Self {
        if info.serves_host() {
            Self::Host
        } else {
            Self::SessionsOnly
        }
    }
}

/// How a sentence names the machine whose daemon rho-ui follows, where it
/// can't say its label: a page's is its server's, as another computer
/// shows it.
pub(crate) const THIS_MACHINE: &str = if cfg!(target_family = "wasm") {
    THE_SERVER
} else {
    "this machine"
};

/// `machine`, called `label`, as a sentence names it.
pub(crate) fn place(machine: &MachineId, label: &str) -> String {
    if crate::workspaces::reads_here(machine) {
        "this machine".to_owned()
    } else {
        label.to_owned()
    }
}

/// What tells that machine from the others in a list of them; `None` in a
/// page, where none is this one.
pub(crate) const THIS_MACHINE_TAG: Option<&str> = if cfg!(target_family = "wasm") {
    None
} else {
    Some("This machine")
};

/// What a page calls its server's machine until its Rho names it, as one
/// before 3.16 never does.
const THE_SERVER: &str = "the server";

/// What the Rho of a page's server calls its machine, once connected. Only
/// a page has this global.
pub(crate) struct ServerName(Option<SharedString>);

impl Global for ServerName {}

impl ServerName {
    /// Notes that the machine of the page's server runs `daemon`, as its
    /// hello named it.
    pub(crate) fn set(daemon: Option<&DaemonIdentity>, cx: &mut App) {
        let name = daemon.map(|daemon| daemon.name.trim());
        let name = name.filter(|name| !name.is_empty());
        cx.set_global(Self(name.map(|name| name.to_owned().into())));
    }
}

/// What the machine whose daemon rho-ui follows is called: as the settings
/// name it, or [`unnamed_label`].
pub(crate) fn local_label(cx: &App) -> SharedString {
    let set = &cx.global::<Settings>().local_label;
    if set == LOCAL {
        unnamed_label(cx)
    } else {
        set.clone()
    }
}

/// What that machine is called while the settings don't name it: [`LOCAL`],
/// or in a page, where that would be the computer it shows on, what its
/// server's Rho calls it.
pub(crate) fn unnamed_label(cx: &App) -> SharedString {
    match cx.try_global::<ServerName>() {
        Some(ServerName(name)) => name.clone().unwrap_or_else(|| THE_SERVER.into()),
        None => LOCAL.into(),
    }
}

/// How a machine's connection is doing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum MachineStatus {
    Connecting,
    /// Connected to a daemon of this rho version, such as `3.0.0`.
    Ready {
        version: SharedString,
        /// How that Rho fits rho-ui.
        fit: Fit,
        serves: Serves,
        /// Whether it updates the rho it runs from, for rho-ui (rho 3.11
        /// on).
        updates_rho: bool,
        /// Which rows it keeps in the user's order.
        keeps_order: KeepsOrder,
    },
    /// Its daemon refused rho-ui for speaking an older protocol; restarting
    /// it into the rho installed there lets it connect, if that rho is new
    /// enough. What that would cut short, when the daemon said.
    OlderDaemon {
        cost: Option<RestartCost>,
    },
    /// Its daemon still refused rho-ui after rho-ui restarted it: the Rho
    /// installed there is older than rho-ui too, and must be updated.
    OlderRho,
    /// Its daemon refused rho-ui for speaking a newer protocol: rho-ui must
    /// be updated, or restarted if it was updated while it ran.
    NewerDaemon,
    /// The network failed the connection; why, in ssh's, the bridge's
    /// or `rho-ui serve`'s words. rho-ui keeps trying, in the background.
    Offline(SharedString),
    /// Couldn't connect, or the connection closed; why, in rho's or ssh's
    /// words. rho-ui waits for the user's Reconnect.
    Failed(Failure),
    /// Its bridge refused rho-ui, or rho-ui didn't send it the token: what
    /// the user fixes in the machine's settings.
    Refused(BridgeRefusal),
    /// Its daemon restarted, as rho-ui expected, but didn't answer again in
    /// time; why the last try failed, in rho's or ssh's words.
    NotBack(SharedString),
    /// Its daemon stopped, as the user asked here or a followed session
    /// heard. rho-ui starts it again only when asked
    /// ([`DaemonAction::Connect`]), and connects by itself once Rho's service
    /// there started it.
    Stopped,
}

/// A connection that waits for the person to act. Keep the reason behind
/// an SSH failure for the inspector, not just its one-line description.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Failure {
    pub(crate) why: SharedString,
    pub(crate) ssh: Option<rho_ui_core::SshFailure>,
}

impl<T: Into<SharedString>> From<T> for Failure {
    fn from(why: T) -> Self {
        Self {
            why: why.into(),
            ssh: None,
        }
    }
}

/// What rho-ui-core makes of a failed connection, for the views.
impl From<ConnectionFailure> for MachineStatus {
    fn from(failure: ConnectionFailure) -> Self {
        match failure {
            ConnectionFailure::OlderDaemon { cost } => Self::OlderDaemon { cost },
            ConnectionFailure::OlderRho => Self::OlderRho,
            ConnectionFailure::NewerDaemon => Self::NewerDaemon,
            ConnectionFailure::Refused(refusal) => Self::Refused(refusal),
            ConnectionFailure::NotBack(why) => Self::NotBack(why.into()),
            ConnectionFailure::Failed(why) => Self::Failed(why.into()),
            ConnectionFailure::Stopped => Self::Stopped,
        }
    }
}

/// How a machine's connection is doing, as its status dot and the words
/// beside it say.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Connection {
    Connected,
    Connecting,
    /// Its daemon stopped.
    Stopped,
    /// Its daemon or its rho is of another protocol than rho-ui.
    Outdated,
    Unreachable,
}

impl Connection {
    /// Of a machine whose connection is doing as `status` says; `None` for
    /// one gone from the settings.
    pub(crate) fn of(status: Option<&MachineStatus>) -> Self {
        match status {
            Some(MachineStatus::Ready { .. }) => Self::Connected,
            Some(MachineStatus::Connecting) => Self::Connecting,
            Some(MachineStatus::Stopped) => Self::Stopped,
            Some(
                MachineStatus::OlderDaemon { .. }
                | MachineStatus::OlderRho
                | MachineStatus::NewerDaemon,
            ) => Self::Outdated,
            Some(
                MachineStatus::Offline(_)
                | MachineStatus::Failed(_)
                | MachineStatus::Refused(_)
                | MachineStatus::NotBack(_),
            )
            | None => Self::Unreachable,
        }
    }

    /// What its row says beside its label, with what it is reached over
    /// when connected ([`Machines::reached_over`]).
    pub(crate) fn words(self, over: &'static str) -> &'static str {
        match self {
            Self::Connected => over,
            Self::Connecting => "connecting",
            Self::Stopped => "stopped",
            Self::Outdated => "needs update",
            Self::Unreachable => "can't reach",
        }
    }

    /// The colour of its status dot.
    pub(crate) fn color(self, cx: &App) -> Hsla {
        let theme = cx.theme();
        match self {
            Self::Connected => theme.success,
            Self::Connecting | Self::Stopped => theme.muted_foreground,
            Self::Outdated => theme.warning,
            Self::Unreachable => theme.danger,
        }
    }
}

/// What the user asked of a machine's daemon, from whichever view;
/// [`Machines`] emits it for [`crate::app::RhoApp`], which holds the
/// connections.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum DaemonAction {
    /// Connect again, starting the daemon if none runs: Reconnect, or Start
    /// after a stop.
    Connect(MachineId),
    /// Restart the daemon, once the user confirms what that cuts short.
    Restart(MachineId),
    /// Restart the daemon now: the user confirmed where they asked, which
    /// said what it cuts short.
    RestartNow(MachineId),
    /// Stop the daemon, once the user confirms what that cuts short.
    Stop(MachineId),
}

/// What rho-ui asks each daemon to list. Each can be refused on its own,
/// and each refusal shows until that listing succeeds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Listing {
    /// The saved sessions.
    Sessions,
    /// The sessions with work under way, as the daemon pushes or the app
    /// polls them.
    Jobs,
}

impl Listing {
    /// What the sidebar says couldn't be done.
    pub(crate) fn failed(self) -> &'static str {
        match self {
            Listing::Sessions => "Couldn't list sessions",
            Listing::Jobs => "Couldn't read which sessions are working",
        }
    }

    /// The name in the element ID of its error.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Listing::Sessions => "sessions",
            Listing::Jobs => "jobs",
        }
    }
}

/// How far the machines' saved sessions have come in ([`Machines::listings`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Listings {
    /// A machine is still connecting.
    Connecting,
    /// A machine is connected, and has yet to list its sessions.
    Loading,
    /// Every machine that is connected has listed its sessions.
    In,
    /// No machine has listed any, for a reason the sidebar's footer gives.
    Missing,
}

/// How a machine's link is down ([`Outage`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Down {
    /// Nothing comes over it, though it is still there, and a fresh one
    /// opens beside it.
    Stalled,
    /// It closed.
    Dropped,
    /// It closed, and the machine answered the last try that no Rho runs
    /// there, where Reconnect starts one.
    NoRho,
    /// Stalled, and a try to connect again found something else wrong, so
    /// nothing dials it: it may yet recover, or the user reconnects.
    Silent,
}

/// Whether a connection followed a session when its machine's link went
/// down.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Hold {
    /// It did, so the daemon keeps the session loaded for a while.
    Followed,
    /// rho-ui had let it go, so the daemon may have unloaded it already.
    LetGo,
}

/// What a session says of how its connection is doing: a title, and what
/// happens meanwhile.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Notice {
    pub(crate) title: String,
    pub(crate) text: String,
}

/// How many seconds rho-ui has to bring a link back before the views say it
/// is down. Whoever reads a session can do nothing about a shorter outage,
/// and on a busy host one takes that long: a redial of `rho-ui serve` has
/// the machine run `rho daemon status` and a login shell.
const UNSAID_FOR: u32 = 10;

/// How far apart two counts of [`Machines::count_outages`] may be. Further,
/// the page was frozen or the computer slept between them.
const COUNTED_WITHIN: Duration = Duration::from_secs(15);

/// A machine's link that stalled or dropped by itself, while
/// rho-ui dials the machine again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Outage {
    down: Down,
    /// How many seconds rho-ui had to bring the link back, and when the last
    /// was counted ([`Machines::count_outages`]).
    seconds: u32,
    counted: SystemTime,
    /// When the link went quiet: nothing came over it since. On the app's
    /// clock, which UI tests drive…
    since: Instant,
    /// …and in wall time, as a laptop's sleep counts, which `Instant`
    /// leaves out on Linux and macOS.
    since_wall: SystemTime,
}

impl Outage {
    pub(crate) fn down(self) -> Down {
        self.down
    }

    /// Whether the views say the link is down: not while it may well be
    /// back in a moment ([`UNSAID_FOR`]), but at once when only the user can
    /// bring it back.
    fn is_said(self) -> bool {
        self.down == Down::Silent || self.seconds > UNSAID_FOR
    }

    /// How long nothing has come over the link, at `now`.
    fn quiet_for(self, now: Instant) -> Duration {
        let wall = SystemTime::now()
            .duration_since(self.since_wall)
            .unwrap_or_default();
        now.saturating_duration_since(self.since).max(wall)
    }

    /// When the link went quiet, in wall time.
    pub(crate) fn since(self) -> SystemTime {
        self.since_wall
    }

    /// What an open session on the machine `label` says of it at `now`.
    pub(crate) fn notice(self, label: &str, now: Instant) -> Notice {
        let quiet = presentation::running(self.quiet_for(now));
        let (title, text) = match self.down {
            Down::Stalled => (
                format!("Waiting on {label}"),
                format!("No response from {label} for {quiet}. Reconnecting…"),
            ),
            Down::Silent => (
                format!("Waiting on {label}"),
                format!("No response from {label} for {quiet}."),
            ),
            Down::Dropped => (
                format!("Reconnecting to {label}"),
                format!("{label} has been offline for {quiet}."),
            ),
            Down::NoRho => (
                format!("Rho isn't running on {label}"),
                "Reconnect starts it.".to_owned(),
            ),
        };
        Notice { title, text }
    }

    /// The sidebar's line for it, naming the machine `label`:
    /// "Reconnecting to devbox · quiet 6s".
    pub(crate) fn line(self, label: &str, now: Instant) -> String {
        let quiet = presentation::running(self.quiet_for(now));
        match self.down {
            Down::Stalled => format!("Reconnecting to {label} · quiet {quiet}"),
            Down::Silent => format!("Waiting on {label} · quiet {quiet}"),
            Down::Dropped => format!("Reconnecting to {label} · offline {quiet}"),
            Down::NoRho => format!("Rho isn't running on {label}"),
        }
    }
}

/// A machine, and what the views show about its daemon.
#[derive(Debug)]
struct Entry {
    machine: Machine,
    status: MachineStatus,
    /// Its link stalled or dropped, while it connects again.
    outage: Option<Outage>,
    /// Whether Rho's service keeps its daemon running, as the daemon last
    /// said, also once it stopped; `None` where none said.
    service: Option<ServiceState>,
    /// Whether its daemon has listed its saved sessions on this connection.
    listed: bool,
    /// Why its daemon refused to list its saved sessions.
    sessions_error: Option<SharedString>,
    /// Why its daemon refused to list its jobs.
    jobs_error: Option<SharedString>,
}

impl Entry {
    fn said_outage(&self) -> Option<Outage> {
        self.outage.filter(|outage| outage.is_said())
    }

    /// Whether the link dropped so lately that no view says so yet: the
    /// machine still shows as it did, though its status is connecting.
    fn dropped_unsaid(&self) -> bool {
        self.status == MachineStatus::Connecting
            && self.outage.is_some_and(|outage| !outage.is_said())
    }

    fn error_mut(&mut self, listing: Listing) -> &mut Option<SharedString> {
        match listing {
            Listing::Sessions => &mut self.sessions_error,
            Listing::Jobs => &mut self.jobs_error,
        }
    }
}

/// A machine as named beside something on it: its label, after its icon,
/// and a moon after it while the machine is asleep, which only the sidebar
/// says ([`Presence::Asleep`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MachineTag {
    pub(crate) label: SharedString,
    pub(crate) icon: MachineIcon,
    pub(crate) asleep: bool,
}

impl MachineTag {
    /// What assistive technology reads of it: its label, with ", asleep"
    /// while the machine is.
    pub(crate) fn spoken(&self) -> SharedString {
        if self.asleep {
            format!("{}, asleep", self.label).into()
        } else {
            self.label.clone()
        }
    }

    /// The tag in small muted text: its icon, then its label, as element
    /// `id`, with a moon while the machine is asleep. Its label is cut
    /// past `cap` and never shrinks short of it; with none, it gives way
    /// to the line. Every machine tag of the sidebar and the session
    /// header is this one.
    pub(crate) fn element(self, id: SharedString, cap: Option<Rems>, theme: &Theme) -> Div {
        let spoken = self.spoken();
        icon_tag(id, self.icon, self.label, spoken, cap, theme)
            .when(self.asleep, |this| this.child(moon(theme)))
    }
}

/// `icon`, then `label`, in small muted text, as element `id`, which
/// assistive technology reads as `spoken`: how a row says where its session
/// is from or runs. For `cap`, see [`MachineTag::element`].
pub(crate) fn icon_tag(
    id: SharedString,
    icon: impl Into<Icon>,
    label: SharedString,
    spoken: SharedString,
    cap: Option<Rems>,
    theme: &Theme,
) -> Div {
    let text = div()
        .id(id)
        .test_support()
        .aria_label(spoken)
        .truncate()
        .map(|text| match cap {
            Some(cap) => text.flex_shrink_0().max_w(cap),
            None => text.min_w_0(),
        });
    h_flex()
        .gap_1()
        .min_w_0()
        .map(|line| match cap {
            Some(_) => line.flex_shrink_0(),
            None => line,
        })
        .text_xs()
        .text_color(theme.muted_foreground)
        .child(icon.into().xsmall().flex_shrink_0())
        .child(text.child(label))
}

/// Every machine rho-ui connects to, this one first, with how each
/// connection is doing: the one record of them the views read.
#[derive(Debug, Default)]
pub(crate) struct Machines {
    list: Vec<Entry>,
    /// What each connected machine's daemon lists of its machines: those
    /// linked with it, whether it accepts vouched devices, and the
    /// machines it removed that some linked machines have yet to unlink
    /// ([`Self::set_mesh`]).
    mesh: HashMap<MachineId, rho_ui_core::Mesh>,
    /// The reads of each machine's links running ([`Self::read_links`]),
    /// and the grant changes asked of it ([`Self::change_grant`]).
    work: HashMap<MachineId, links::LinkWork>,
    /// Each join through a machine, adding the machines it is linked with
    /// ([`Self::start_join`]).
    joins: HashMap<MachineId, ViaJoin>,
    /// Retry storage without asking the destination to issue another key.
    #[cfg(not(target_family = "wasm"))]
    unkept: HashMap<rho_ui_core::DaemonId, (rho_ui_core::Added, Vec<rho_ui_core::LocalNetwork>)>,
}

impl EventEmitter<DaemonAction> for Machines {}

/// What the views say of a daemon that refused rho-ui for its older
/// protocol ([`MachineStatus::OlderDaemon`]).
pub(crate) const OLDER_DAEMON: &str =
    "Rho there is out of date. Restart it to use the installed version.";

/// What the views say of a machine whose daemon still refused rho-ui after
/// a restart ([`MachineStatus::OlderRho`]).
pub(crate) const OLDER_RHO: &str = "Rho there is too old. Update it to connect.";

/// What the views say of a daemon that refused rho-ui for its newer
/// protocol ([`MachineStatus::NewerDaemon`]).
pub(crate) const NEWER_DAEMON: &str =
    "Rho there is newer than Rho UI. Update or restart Rho UI to connect.";

/// Asks for `action`, which `machines` passes on; see [`DaemonAction`].
pub(crate) fn ask(machines: &Entity<Machines>, action: DaemonAction, cx: &mut App) {
    machines.update(cx, |_, cx| cx.emit(action));
}

/// Why `machine`'s daemon can't be asked yet, in a line for the user;
/// `None` once it is connected.
pub(crate) fn unreachable_note(machines: &Machines, machine: &MachineId) -> Option<String> {
    let label = machines.label(machine);
    match machines.status(machine) {
        None | Some(MachineStatus::Connecting) => Some(format!("Connecting to {label}…")),
        Some(MachineStatus::Offline(why) | MachineStatus::Failed(Failure { why, .. })) => {
            Some(format!("Can't reach {label}: {why}"))
        }
        Some(MachineStatus::Refused(why)) => Some(format!("Can't reach {label}: {why}")),
        Some(MachineStatus::OlderDaemon { .. }) => Some(format!(
            "Rho on {label} is older than Rho UI: restart it to connect"
        )),
        Some(MachineStatus::OlderRho) => Some(format!(
            "Rho on {label} is older than Rho UI: update it there to connect"
        )),
        Some(MachineStatus::NewerDaemon) => Some(format!(
            "Rho on {label} is newer than Rho UI: update Rho UI to connect"
        )),
        Some(MachineStatus::NotBack(why)) => {
            Some(format!("Rho on {label} didn't come back: {why}"))
        }
        Some(MachineStatus::Stopped) => Some(format!("Rho on {label} is stopped")),
        Some(MachineStatus::Ready { .. }) => None,
    }
}

/// The machine whose keychain keeps the tokens, where it isn't this one: a
/// page's server.
pub(crate) fn keychain_server(cx: &App) -> Option<SharedString> {
    crate::keys::in_page(cx).then(|| local_label(cx))
}

/// What rho-ui says of `error`, in one line: the keychain's of this
/// computer, or in a browser of `server`.
pub(crate) fn keychain_note(error: &KeychainError, server: Option<SharedString>) -> SharedString {
    let on = server.map_or_else(String::new, |server| format!(" on {server}"));
    match error {
        KeychainError::Missing => {
            format!("No keychain{on}. Install gnome-keyring or KWallet.").into()
        }
        KeychainError::Locked => format!("The keychain{on} is locked.").into(),
        KeychainError::Failed(why) => format!("The keychain{on} failed: {why}").into(),
    }
}

/// That no token is kept for a bridge machine, and where.
pub(crate) fn no_token(cx: &App) -> SharedString {
    match keychain_server(cx) {
        Some(server) => format!("No token in the keychain on {server}.").into(),
        None => "No token in the keychain.".into(),
    }
}

/// Why rho-ui can't reach a machine, as an alert says it
/// ([`Machines::unreached`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Unreached {
    pub(crate) title: String,
    pub(crate) why: String,
}

impl Machines {
    /// Why rho-ui can't reach `id`, whose connection failed; `None` for one
    /// connected, connecting, stopped, or of another protocol. A remote
    /// machine that trying again won't bring back says that it waits for
    /// Reconnect, as the others are tried again by themselves.
    pub(crate) fn unreached(&self, id: &MachineId, cx: &App) -> Option<Unreached> {
        let label = self.label(id);
        let cant_reach = format!("Can't reach {label}");
        let (title, why, waits) = match self.status(id)? {
            MachineStatus::Offline(why) => (cant_reach, why.to_string(), false),
            MachineStatus::Failed(Failure { why, .. }) => (cant_reach, why.to_string(), true),
            MachineStatus::Refused(refusal) => {
                let why = match refusal {
                    BridgeRefusal::Keychain(why) => keychain_note(why, keychain_server(cx)),
                    BridgeRefusal::NoToken => no_token(cx),
                    other => other.to_string().into(),
                };
                (cant_reach, why.to_string(), true)
            }
            MachineStatus::NotBack(why) => (
                format!("Rho on {label} didn't come back"),
                why.to_string(),
                true,
            ),
            MachineStatus::Connecting
            | MachineStatus::Ready { .. }
            | MachineStatus::OlderDaemon { .. }
            | MachineStatus::OlderRho
            | MachineStatus::NewerDaemon
            | MachineStatus::Stopped => return None,
        };
        let why = if waits && !id.is_local() {
            let end = if why.ends_with(['.', '!', '?']) {
                ""
            } else {
                "."
            };
            format!("{why}{end} Rho UI won't try again until you press Reconnect.")
        } else {
            why
        };
        Some(Unreached { title, why })
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = &Machine> {
        self.list.iter().map(|entry| &entry.machine)
    }

    /// Machines seen only through a link can run sessions for a peer, but
    /// host calls such as cloning need a direct connection from Rho UI.
    pub(crate) fn indirect(&self, cx: &App) -> Vec<MachineId> {
        let mut known: std::collections::HashSet<_> = self
            .iter()
            .filter_map(|m| KnownDaemons::of(&m.id, cx))
            .collect();
        self.iter()
            .filter_map(|m| self.mesh.get(&m.id))
            .flat_map(|mesh| &mesh.links)
            .filter(|link| {
                !matches!(link.state, rho_ui_core::LinkState::Unlinked { .. })
                    && known.insert(link.machine.clone())
            })
            .map(|link| MachineId::linked(&link.machine))
            .collect()
    }

    /// Follows the settings: `wanted` in their order. A machine kept keeps
    /// its status until its connection says otherwise.
    pub(crate) fn set(&mut self, wanted: Vec<Machine>) {
        let mut old = std::mem::take(&mut self.list);
        self.list = wanted
            .into_iter()
            .map(
                |machine| match old.iter().position(|entry| entry.machine.id == machine.id) {
                    Some(ix) => Entry {
                        machine,
                        ..old.swap_remove(ix)
                    },
                    None => Entry {
                        machine,
                        status: MachineStatus::Connecting,
                        outage: None,
                        service: None,
                        listed: false,
                        sessions_error: None,
                        jobs_error: None,
                    },
                },
            )
            .collect();
        let list = &self.list;
        let kept = |id: &MachineId| list.iter().any(|entry| entry.machine.id == *id);
        self.mesh.retain(|id, _| kept(id));
        self.work.retain(|id, _| kept(id));
        self.joins.retain(|id, _| kept(id));
    }

    /// Whether rho-ui is a page of `rho-ui serve`, so that even
    /// [`MachineId::local`] is another computer than the one it shows on.
    pub(crate) fn in_page(&self) -> bool {
        self.get(&MachineId::local())
            .is_some_and(|machine| matches!(machine.target, DaemonTarget::Server(_)))
    }

    pub(crate) fn get(&self, id: &MachineId) -> Option<&Machine> {
        self.entry(id).map(|entry| &entry.machine)
    }

    fn entry(&self, id: &MachineId) -> Option<&Entry> {
        self.list.iter().find(|entry| entry.machine.id == *id)
    }

    fn entry_mut(&mut self, id: &MachineId) -> Option<&mut Entry> {
        self.list.iter_mut().find(|entry| entry.machine.id == *id)
    }

    /// What `id` is called ([`Self::name`]); once neither the settings
    /// nor a link names it, its ID, or "another machine" for one seen
    /// through a link, whose ID is no name.
    pub(crate) fn label(&self, id: &MachineId) -> SharedString {
        self.name(id).unwrap_or_else(|| match id.linked_daemon() {
            Some(_) => "another machine".into(),
            None => id.as_str().into(),
        })
    }

    /// What `id` is called, as the settings name it, or for a machine seen
    /// through a link ([`MachineId::linked`]), as a connected machine's link
    /// to it does.
    pub(crate) fn name(&self, id: &MachineId) -> Option<SharedString> {
        if let Some(machine) = self.get(id) {
            return Some(machine.label.clone());
        }
        let daemon = id.linked_daemon()?;
        let mut links = self.mesh.values().flat_map(|mesh| &mesh.links);
        links
            .find(|link| link.machine == daemon)
            .map(|link| link.name.clone().into())
    }

    /// What shows beside `id`'s label; its default once it is gone from
    /// the settings.
    pub(crate) fn icon(&self, id: &MachineId) -> MachineIcon {
        self.get(id)
            .map_or_else(|| MachineIcon::default_for(id), |machine| machine.icon)
    }

    /// What assistive technology calls `id`: its label, with its ID after
    /// it where another machine shows the same label, so names built on it
    /// stay unique.
    pub(crate) fn spoken_label(&self, id: &MachineId) -> String {
        let label = self.label(id);
        let showing = self.iter().filter(|machine| machine.label == label).count();
        if showing > 1 {
            format!("{label} ({id})")
        } else {
            label.to_string()
        }
    }

    /// The accessible name of `action`, a control's visible label without
    /// its ellipsis, on machine `id`: "{action} on {spoken label}", so the
    /// same control on two machines tells apart.
    pub(crate) fn control_name(&self, action: &str, id: &MachineId) -> SharedString {
        let action = action.trim_end_matches('…');
        format!("{action} on {}", self.spoken_label(id)).into()
    }

    /// Whether there is more than this machine, so labels tell machines
    /// apart.
    pub(crate) fn several(&self) -> bool {
        self.list.len() > 1
    }

    /// Where projects are cloned on `id`; see [`Machine::clone_folder`].
    pub(crate) fn clone_folder(&self, id: &MachineId) -> SharedString {
        self.get(id)
            .map_or_default(|machine| machine.clone_folder.clone())
    }

    /// What to show beside something on `id`: none with one machine, where
    /// it would tell nothing.
    pub(crate) fn tag(&self, id: &MachineId) -> Option<MachineTag> {
        self.several().then(|| MachineTag {
            label: self.label(id),
            icon: self.icon(id),
            asleep: false,
        })
    }

    /// The label and icon of `id` when it is remote: the tag shown where
    /// this machine goes without saying.
    pub(crate) fn remote_tag(&self, id: &MachineId) -> Option<MachineTag> {
        (!id.is_local()).then(|| MachineTag {
            label: self.label(id),
            icon: self.icon(id),
            asleep: false,
        })
    }

    /// The label of `id` when files attached here upload to it, as its agent
    /// can't read them here; see [`crate::composer::ComposerState`].
    pub(crate) fn upload_label(&self, id: &MachineId) -> Option<SharedString> {
        (!reads_here(id)).then(|| self.label(id))
    }

    pub(crate) fn status(&self, id: &MachineId) -> Option<&MachineStatus> {
        self.entry(id).map(|entry| &entry.status)
    }

    /// The label and icon of the button that connects `id`
    /// ([`DaemonAction::Connect`]): one that stopped is started.
    pub(crate) fn connect_label(&self, id: &MachineId) -> (&'static str, Lucide) {
        match self.status(id) {
            Some(MachineStatus::Stopped) => ("Start", Lucide::Play),
            _ => ("Reconnect", Lucide::RotateCw),
        }
    }

    /// Whether `id`'s daemon refused rho-ui for its older protocol and
    /// rho-ui can restart it: only through the machine's `rho`, since the
    /// daemon takes no request.
    pub(crate) fn restarts_older(&self, id: &MachineId) -> bool {
        self.entry(id).is_some_and(|entry| {
            matches!(entry.status, MachineStatus::OlderDaemon { .. }) && entry.machine.rho.is_some()
        })
    }

    /// Records how `id`'s connection is doing. A new connection, or none,
    /// starts its listings over, so their refusals go. Returns whether
    /// anything changed.
    pub(crate) fn set_status(&mut self, id: &MachineId, status: MachineStatus) -> bool {
        let Some(entry) = self.entry_mut(id) else {
            return false;
        };
        // Its link is down while it connects again, and no longer once it
        // is connected, refused, or stopped.
        let outage_ended = status != MachineStatus::Connecting && entry.outage.take().is_some();
        let changed = entry.status != status;
        if changed {
            entry.status = status;
            entry.listed = false;
            entry.sessions_error = None;
            entry.jobs_error = None;
            if matches!(entry.status, MachineStatus::Ready { .. }) {
                self.resume_socket_join(id);
            }
        }
        changed || outage_ended
    }

    /// What `id` is reached over, as its row says while it is connected:
    /// "this machine", or in a page "server", "ssh" or "bridge".
    pub(crate) fn reached_over(&self, id: &MachineId) -> &'static str {
        if id.is_local() {
            return if self.in_page() {
                "server"
            } else {
                "this machine"
            };
        }
        match self.get(id).map(|machine| &machine.target) {
            #[cfg(not(target_family = "wasm"))]
            Some(DaemonTarget::Bridge(_)) => "bridge",
            Some(DaemonTarget::Linked(_)) => "bridge",
            _ => "ssh",
        }
    }

    /// The state of the service that keeps `id`'s daemon running, as the
    /// daemon last said.
    pub(crate) fn service(&self, id: &MachineId) -> Option<ServiceState> {
        self.entry(id)?.service
    }

    /// Records the state of `id`'s service. Whether it changed.
    pub(crate) fn set_service(&mut self, id: &MachineId, service: Option<ServiceState>) -> bool {
        self.entry_mut(id)
            .is_some_and(|entry| std::mem::replace(&mut entry.service, service) != service)
    }

    /// Whether `id`'s link is down, and since when. A view says so only of
    /// [`Self::said_outage`].
    pub(crate) fn outage(&self, id: &MachineId) -> Option<Outage> {
        self.entry(id)?.outage
    }

    /// `id`'s outage, once it has lasted long enough to say so.
    pub(crate) fn said_outage(&self, id: &MachineId) -> Option<Outage> {
        self.entry(id)?.said_outage()
    }

    /// Records that `id`'s link is `down` at `now`, after nothing came
    /// over it for `quiet`, unless it was down already, which keeps when it
    /// went quiet. It stays down while the machine connects
    /// ([`Self::set_status`]), or until it comes back by itself
    /// ([`Self::end_outage`]). Whether anything changed.
    pub(crate) fn link_down(
        &mut self,
        id: &MachineId,
        down: Down,
        now: Instant,
        quiet: Duration,
    ) -> bool {
        let Some(entry) = self.entry_mut(id) else {
            return false;
        };
        let wall = SystemTime::now();
        let outage = Some(match entry.outage {
            Some(was) => Outage { down, ..was },
            None => Outage {
                down,
                seconds: 0,
                counted: wall,
                since: now.checked_sub(quiet).unwrap_or(now),
                since_wall: wall.checked_sub(quiet).unwrap_or(wall),
            },
        });
        std::mem::replace(&mut entry.outage, outage) != outage
    }

    /// `id`'s stalled link moves again. Whether it was down.
    pub(crate) fn end_outage(&mut self, id: &MachineId) -> bool {
        self.entry_mut(id)
            .is_some_and(|entry| entry.outage.take().is_some())
    }

    /// Whether any machine's link is down.
    pub(crate) fn any_outage(&self) -> bool {
        self.list.iter().any(|entry| entry.outage.is_some())
    }

    /// Counts one more second of each link that is down: to call every
    /// second. The count starts over while the window can't be seen, and
    /// after the page was frozen or the computer slept, when nothing could
    /// bring the link back: whoever returns isn't met by an outage that is
    /// about to end. Whether that changed what the views say.
    pub(crate) fn count_outages(&mut self, visibility: WindowVisibility) -> bool {
        let now = SystemTime::now();
        let mut changed = false;
        for entry in &mut self.list {
            let Some(outage) = &mut entry.outage else {
                continue;
            };
            let was_said = outage.is_said();
            let since = now.duration_since(outage.counted).unwrap_or_default();
            let ran = visibility.is_visible() && since < COUNTED_WITHIN;
            outage.seconds = if ran { outage.seconds + 1 } else { 0 };
            outage.counted = now;
            changed |= outage.is_said() != was_said;
        }
        changed
    }

    /// Records why `id`'s daemon refused `listing`, or with `None` that it
    /// listed it. Returns whether that changed.
    pub(crate) fn set_error(
        &mut self,
        id: &MachineId,
        listing: Listing,
        error: Option<SharedString>,
    ) -> bool {
        let Some(entry) = self.entry_mut(id) else {
            return false;
        };
        let first = listing == Listing::Sessions && error.is_none() && !entry.listed;
        entry.listed |= first;
        let slot = entry.error_mut(listing);
        let changed = first || *slot != error;
        *slot = error;
        changed
    }

    /// Whether `id`'s daemon refused the last list of its saved sessions.
    pub(crate) fn sessions_refused(&self, id: &MachineId) -> bool {
        self.entry(id)
            .is_some_and(|entry| entry.sessions_error.is_some())
    }

    /// How far the saved sessions of every machine have come in, for a list
    /// with none to show.
    pub(crate) fn listings(&self) -> Listings {
        let any = |which: fn(&Entry) -> bool| self.list.iter().any(which);
        if any(|entry| entry.status == MachineStatus::Connecting) {
            Listings::Connecting
        } else if any(|entry| {
            matches!(entry.status, MachineStatus::Ready { .. })
                && !entry.listed
                && entry.sessions_error.is_none()
        }) {
            Listings::Loading
        } else if any(|entry| entry.listed) {
            Listings::In
        } else {
            Listings::Missing
        }
    }

    /// Each machine with something wrong: its ID, how its connection is
    /// doing, and each listing its daemon refused, with why. A Rho that
    /// doesn't fit rho-ui ([`Fit`]) is something wrong, and so is a link
    /// that is down, once it has been for a while
    /// ([`Self::said_outage`]). In a browser, what keeps the page from its
    /// server keeps it from every machine, so only the server's own then
    /// has it.
    pub(crate) fn troubles(
        &self,
    ) -> impl Iterator<Item = (&MachineId, &MachineStatus, Vec<(Listing, &SharedString)>)> {
        self.list.iter().filter_map(|entry| {
            let refused: Vec<(Listing, &SharedString)> = [
                (Listing::Sessions, entry.sessions_error.as_ref()),
                (Listing::Jobs, entry.jobs_error.as_ref()),
            ]
            .into_iter()
            .filter_map(|(listing, error)| Some((listing, error?)))
            .collect();
            let ready = matches!(entry.status, MachineStatus::Ready { fit: Fit::Fits, .. });
            let fine = ready && entry.said_outage().is_none() && refused.is_empty();
            let fine = fine || entry.dropped_unsaid();
            (!fine && !self.is_cut_off_with_server(entry)).then_some((
                &entry.machine.id,
                &entry.status,
                refused,
            ))
        })
    }

    /// Whether `entry` is a remote machine a page can't reach for the
    /// reason it can't reach its server's own.
    fn is_cut_off_with_server(&self, entry: &Entry) -> bool {
        let through_server = |entry: &&Entry| match entry.machine.target {
            DaemonTarget::Server(_) | DaemonTarget::Linked(_) => true,
            #[cfg(not(target_family = "wasm"))]
            _ => false,
        };
        let server = self.entry(&MachineId::local()).filter(through_server);
        let remote = Some(entry).filter(|entry| !entry.machine.id.is_local());
        remote
            .filter(through_server)
            .zip(server)
            .is_some_and(|(remote, server)| {
                let both_down = remote.said_outage().is_some() && server.said_outage().is_some();
                let failed_alike = matches!(
                    remote.status,
                    MachineStatus::Offline(_) | MachineStatus::Failed(_)
                ) && remote.status == server.status;
                both_down || failed_alike
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A page that lost its server says so once, not for each machine the
    /// server reaches for it; one that went on its own still shows.
    #[test]
    fn a_page_says_once_that_its_server_is_gone() {
        let server = rho_ui_core::ServerTarget::new("http://127.0.0.1:8765", "token", "1.0.0");
        let devbox = RemoteMachine::new("devbox").id();
        let machine = |id: &MachineId, target| Machine {
            id: id.clone(),
            label: id.to_string().into(),
            icon: MachineIcon::Server,
            target,
            rho: None,
            clone_folder: SharedString::default(),
        };
        let mut machines = Machines::default();
        let local = MachineId::local();
        let linked = MachineId::remote("linked");
        let address = BridgeAddress::parse("ws://127.0.0.1:8766").expect("an address");
        let over_bridge = RemoteMachine::bridge(linked.clone(), address, Vec::new());
        machines.set(vec![
            machine(&local, DaemonTarget::Server(server.clone())),
            machine(&linked, over_bridge.server_targets(&server).daemon),
            machine(&devbox, DaemonTarget::Server(server.with_machine("devbox"))),
        ]);
        let wrong = |machines: &Machines| -> Vec<MachineId> {
            machines.troubles().map(|(id, ..)| id.clone()).collect()
        };
        let now = Instant::now();
        machines.link_down(&devbox, Down::Dropped, now, Duration::ZERO);
        machines.link_down(&linked, Down::Dropped, now, Duration::ZERO);
        machines.link_down(&local, Down::Dropped, now, Duration::ZERO);
        while !machines.count_outages(WindowVisibility::Visible) {}
        assert_eq!(
            wrong(&machines),
            std::slice::from_ref(&local),
            "both links are down"
        );
        machines.end_outage(&local);
        machines.link_down(&local, Down::Dropped, now, Duration::ZERO);
        assert_eq!(
            wrong(&machines),
            [linked.clone(), devbox.clone()],
            "the server's went only now, theirs a while ago"
        );

        let offline = MachineStatus::Offline("no answer".into());
        machines.set_status(&local, offline.clone());
        machines.set_status(&devbox, offline.clone());
        machines.set_status(&linked, offline);
        assert_eq!(
            wrong(&machines),
            std::slice::from_ref(&local),
            "neither was reached"
        );

        let failed = |why: &'static str| MachineStatus::Failed(why.into());
        machines.set_status(&local, failed("out of date"));
        machines.set_status(&devbox, failed("out of date"));
        machines.set_status(&linked, failed("out of date"));
        assert_eq!(
            wrong(&machines),
            std::slice::from_ref(&local),
            "refused alike"
        );
        machines.set_status(&devbox, failed("no route to devbox"));
        assert_eq!(wrong(&machines), [local, devbox], "each for its own reason");
    }

    /// A link that is down is said to be once rho-ui had its time to bring it
    /// back, which a page that was asleep, frozen or out of sight didn't:
    /// whoever comes back to its tab gets the whole of it. One that only the
    /// user can bring back is said at once. The notice then says how long
    /// it has really been.
    #[test]
    fn an_outage_is_said_once_it_has_lasted_in_sight() {
        use WindowVisibility::{Hidden, Visible};

        let devbox = RemoteMachine::new("devbox");
        let (id, targets) = (devbox.id(), devbox.targets(&Keychain::Os));
        let mut machines = Machines::default();
        machines.set(vec![Machine {
            id: id.clone(),
            label: "devbox".into(),
            icon: MachineIcon::Server,
            target: targets.daemon,
            rho: targets.rho,
            clone_folder: SharedString::default(),
        }]);
        let now = Instant::now();
        let count = |machines: &mut Machines, seconds: u32, visibility| {
            (0..seconds).any(|_| machines.count_outages(visibility))
        };

        // It went quiet a minute ago, all of which the computer slept.
        machines.link_down(&id, Down::Stalled, now, Duration::from_secs(60));
        assert_eq!(machines.said_outage(&id), None);
        assert!(!count(&mut machines, UNSAID_FOR, Visible));
        assert!(count(&mut machines, 1, Visible));
        let said = machines.said_outage(&id).expect("it is said");
        assert!(said.quiet_for(now) >= Duration::from_secs(60));

        // Another tab is in front for a while, then this one is.
        assert!(count(&mut machines, 1, Hidden));
        assert!(!count(&mut machines, 300, Hidden), "nobody sees it");
        assert!(!count(&mut machines, UNSAID_FOR, Visible), "just back");
        assert!(count(&mut machines, 1, Visible));

        // The computer sleeps for an hour between two counts.
        let outage = machines
            .entry_mut(&id)
            .and_then(|entry| entry.outage.as_mut());
        outage.expect("it is down").counted -= Duration::from_secs(3600);
        assert!(count(&mut machines, 1, Visible), "just awake");
        assert!(!count(&mut machines, UNSAID_FOR, Visible));
        assert!(count(&mut machines, 1, Visible));

        machines.end_outage(&id);
        machines.link_down(&id, Down::Dropped, now, Duration::ZERO);
        assert_eq!(machines.said_outage(&id), None, "another starts over");
        machines.link_down(&id, Down::Silent, now, Duration::ZERO);
        assert!(machines.said_outage(&id).is_some(), "nothing redials it");
    }

    /// The saved-session listing and the job listing each say why they were
    /// refused; one succeeding never clears or hides the other's reason,
    /// and a new connection starts both over.
    #[test]
    fn each_listing_keeps_its_own_refusal() {
        let remote = RemoteMachine::new("workstation");
        let id = remote.id();
        let mut machines = Machines::default();
        let targets = remote.targets(&Keychain::Os);
        machines.set(vec![Machine {
            id: id.clone(),
            label: "workstation".into(),
            icon: MachineIcon::Server,
            target: targets.daemon,
            rho: targets.rho,
            clone_folder: SharedString::default(),
        }]);
        let ready = || MachineStatus::Ready {
            version: "3.0.0".into(),
            fit: Fit::Fits,
            serves: Serves::Host,
            updates_rho: true,
            keeps_order: KeepsOrder::Always,
        };
        assert!(machines.set_status(&id, ready()));
        let refused = |machines: &Machines| -> Vec<(Listing, String)> {
            machines
                .troubles()
                .flat_map(|(_, _, refused)| refused)
                .map(|(listing, error)| (listing, error.to_string()))
                .collect()
        };
        assert_eq!(refused(&machines), Vec::<(Listing, String)>::new());

        assert!(machines.set_error(&id, Listing::Sessions, Some("no list".into())));
        assert!(machines.set_error(&id, Listing::Jobs, Some("no jobs".into())));
        assert!(!machines.set_error(&id, Listing::Jobs, Some("no jobs".into())));
        assert_eq!(
            refused(&machines),
            [
                (Listing::Sessions, "no list".to_owned()),
                (Listing::Jobs, "no jobs".to_owned())
            ]
        );
        // The job listing recovers; the saved list still fails.
        assert!(machines.set_error(&id, Listing::Jobs, None));
        assert_eq!(
            refused(&machines),
            [(Listing::Sessions, "no list".to_owned())]
        );

        assert!(machines.set_status(&id, MachineStatus::Connecting));
        assert!(
            refused(&machines).is_empty(),
            "a new connection starts over"
        );
    }

    /// An empty list says "No sessions yet" only once a machine has listed
    /// its sessions: not while one connects or has yet to answer, nor when
    /// none could be asked, and not again on a new connection.
    #[test]
    fn no_sessions_are_told_from_none_listed_yet() {
        let remote = RemoteMachine::new("workstation");
        let (id, targets) = (remote.id(), remote.targets(&Keychain::Os));
        let mut machines = Machines::default();
        machines.set(vec![Machine {
            id: id.clone(),
            label: "workstation".into(),
            icon: MachineIcon::Server,
            target: targets.daemon,
            rho: targets.rho,
            clone_folder: SharedString::default(),
        }]);
        let ready = || MachineStatus::Ready {
            version: "3.0.0".into(),
            fit: Fit::Fits,
            serves: Serves::Host,
            updates_rho: true,
            keeps_order: KeepsOrder::Always,
        };
        assert_eq!(machines.listings(), Listings::Connecting);
        machines.set_status(&id, ready());
        assert_eq!(machines.listings(), Listings::Loading);
        machines.set_error(&id, Listing::Jobs, None);
        assert_eq!(machines.listings(), Listings::Loading, "only its jobs");
        machines.set_error(&id, Listing::Sessions, Some("no list".into()));
        assert_eq!(machines.listings(), Listings::Missing);
        assert!(machines.set_error(&id, Listing::Sessions, None));
        assert_eq!(machines.listings(), Listings::In);
        machines.set_status(&id, MachineStatus::Offline("no route".into()));
        assert_eq!(machines.listings(), Listings::Missing);
        machines.set_status(&id, ready());
        assert_eq!(machines.listings(), Listings::Loading);
    }

    /// A page calls its server's machine what its Rho does, "the server"
    /// while that isn't known, and what the settings do over both; the
    /// desktop app has only the settings.
    #[test]
    fn a_page_calls_its_server_by_name() {
        let cx = gpui_kit::TestAppContext::single();
        cx.update(|cx| {
            cx.set_global(Settings::default());
            assert_eq!(local_label(cx), LOCAL, "on the desktop");
            ServerName::set(None, cx);
            assert_eq!(local_label(cx), THE_SERVER);
            let id =
                rho_ui_core::DaemonId::new("00000000-0000-4000-8000-000000000001").expect("a UUID");
            ServerName::set(Some(&DaemonIdentity::new(id, "devbox")), cx);
            assert_eq!(local_label(cx), "devbox");
            cx.global_mut::<Settings>().local_label = "studio".into();
            assert_eq!(local_label(cx), "studio");
        });
    }

    /// A new machine's ID is its host, made one the settings file keeps,
    /// numbered past the IDs other machines have and this machine's.
    #[test]
    fn a_new_machine_takes_a_free_id_from_its_host() {
        let taken = ["devbox", "devbox-2"];
        let new = |base: &str| MachineId::new_remote(base, |id| taken.contains(&id)).to_string();
        assert_eq!(new("100.101.102.103"), "100.101.102.103");
        assert_eq!(new("devbox"), "devbox-3");
        assert_eq!(new("local"), "local-2");
        assert_eq!(new("-two words=x"), "two-words-x");
        assert_eq!(new(""), "machine");
        for id in ["100.101.102.103", "devbox-3", "local-2", "two-words-x"] {
            assert_eq!(id_problem(id), None, "{id}");
        }
    }

    #[test]
    fn hosts_that_ssh_would_misread_are_refused() {
        assert_eq!(host_problem("workstation"), None);
        assert_eq!(host_problem("me@node0.example.edu"), None);
        assert!(host_problem("").is_some());
        assert!(host_problem("local").is_some(), "this machine's ID");
        assert!(host_problem("-oProxyCommand=x").is_some(), "an option");
        assert!(host_problem("two words").is_some());
        assert!(
            host_problem("a=b").is_some(),
            "the settings file splits at ="
        );
    }
}
