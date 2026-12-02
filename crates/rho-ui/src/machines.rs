//! The machines rho-ui reaches: this one, whose daemon follows the rho home,
//! and the remote machines the settings list, each reached over SSH (from a
//! browser, by the server over SSH). Every
//! session, project and folder belongs to one machine, so the sidebar lists
//! the sessions of all of them side by side, each labelled with its
//! machine.

use std::{fmt, path::PathBuf, time::Duration};

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{App, Entity, EventEmitter, Hsla, SharedString};
#[cfg(target_family = "wasm")]
use rho_ui_core::ServerTarget;
#[cfg(not(target_family = "wasm"))]
use rho_ui_core::SshTarget;
use rho_ui_core::{DaemonTarget, RestartCost, RhoInstall, SessionId};
use web_time::{Instant, SystemTime};

use crate::{forge::CliPaths, machine_icon::MachineIcon, time};

/// Names a machine in the settings and the state database: [`LOCAL`] for
/// this one, else the SSH host a remote machine is reached at.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct MachineId(SharedString);

/// The ID of this machine. No remote machine may use it as its host.
pub(crate) const LOCAL: &str = "local";

impl MachineId {
    pub(crate) fn local() -> Self {
        Self(LOCAL.into())
    }

    /// The remote machine reached at SSH host `host`.
    pub(crate) fn remote(host: &str) -> Self {
        Self(host.to_owned().into())
    }

    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }

    /// Whether this is the machine rho-ui runs on, whose files it can read
    /// itself: to find a folder's git repository, or to offer the desktop's
    /// folder chooser.
    pub(crate) fn is_local(&self) -> bool {
        self.0 == LOCAL
    }
}

/// For IDs read back from the state database.
impl From<&str> for MachineId {
    fn from(id: &str) -> Self {
        Self(id.to_owned().into())
    }
}

impl fmt::Display for MachineId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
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
    /// for a daemon reached at a socket alone, whose rho isn't rho-ui's.
    pub(crate) rho: Option<RhoInstall>,
    /// Where projects are cloned on it, as set in the settings: absolute,
    /// or from its home directory. Empty means `$RHO_HOME/projects`, as
    /// that machine sees it; see [`crate::cloning`].
    pub(crate) clone_folder: SharedString,
}

/// A remote machine as the settings file lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RemoteMachine {
    /// Any destination `ssh` accepts, such as a host in `~/.ssh/config`.
    /// Also the machine's ID, so changing it makes another machine.
    pub(crate) host: String,
    /// What the sidebar calls it; the host when empty.
    pub(crate) label: String,
    /// The `rho` program on the remote machine. A non-interactive SSH
    /// session may lack the `PATH` a terminal has, so this can be an
    /// absolute or `~/` path.
    pub(crate) rho: String,
    /// See [`Machine::clone_folder`].
    pub(crate) clone_folder: String,
    /// The icon chosen for it; `None` shows [`MachineIcon::default_for`]
    /// it.
    pub(crate) icon: Option<MachineIcon>,
    /// Its forge CLIs' programs, as Settings → Source control sets them.
    pub(crate) cli: CliPaths,
}

/// The program a remote machine runs when none is set.
pub(crate) const DEFAULT_REMOTE_RHO: &str = "rho";

impl RemoteMachine {
    pub(crate) fn new(host: &str) -> Self {
        Self {
            host: host.to_owned(),
            label: String::new(),
            rho: DEFAULT_REMOTE_RHO.to_owned(),
            clone_folder: String::new(),
            icon: None,
            cli: CliPaths::default(),
        }
    }

    pub(crate) fn id(&self) -> MachineId {
        MachineId::remote(&self.host)
    }

    /// The label to show: the one set, else the host.
    pub(crate) fn shown_label(&self) -> &str {
        if self.label.is_empty() {
            &self.host
        } else {
            &self.label
        }
    }
}

/// Why a host can't name a remote machine: `ssh` would read it as
/// something else, or the settings file couldn't keep it.
pub(crate) fn host_problem(host: &str) -> Option<&'static str> {
    if host.is_empty() {
        Some("Enter the SSH host")
    } else if host == LOCAL {
        Some("\"local\" names this machine")
    } else if host.starts_with('-') || host.contains(|c: char| c.is_whitespace() || c == '=') {
        Some("An SSH host has no spaces or =, and doesn't start with -")
    } else {
        None
    }
}

/// How rho-ui reaches a machine: its daemon, and its `rho` program apart
/// from the daemon.
#[derive(Clone, Debug)]
pub(crate) struct Reach {
    pub(crate) daemon: DaemonTarget,
    /// See [`Machine::rho`].
    pub(crate) rho: Option<RhoInstall>,
}

#[cfg(not(target_family = "wasm"))]
impl RemoteMachine {
    /// How rho-ui reaches it: over ssh.
    pub(crate) fn ssh_reach(&self) -> Reach {
        let target = SshTarget::new(self.host.clone()).with_rho(self.rho.clone());
        Reach {
            daemon: DaemonTarget::Ssh(target.clone()),
            rho: Some(RhoInstall::Ssh(target)),
        }
    }
}

#[cfg(target_family = "wasm")]
impl RemoteMachine {
    /// How a browser reaches it: through `server`, which reaches it over
    /// ssh as the desktop app on the server's machine would.
    pub(crate) fn server_reach(&self, server: &ServerTarget) -> Reach {
        let target = server
            .clone()
            .with_machine(self.host.clone())
            .with_rho(self.rho.clone());
        Reach {
            daemon: DaemonTarget::Server(target.clone()),
            rho: Some(RhoInstall::Server(target)),
        }
    }
}

/// How a machine's connection is doing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum MachineStatus {
    Connecting,
    /// Connected to a daemon of this rho version, such as `3.0.0`, which
    /// runs as process `pid` there.
    Ready {
        version: SharedString,
        pid: u32,
        /// Whether the daemon is another build than rho-ui's, so a request
        /// may fail until it restarts.
        another_build: bool,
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
    /// Couldn't connect, or the connection closed; why, in rho's or ssh's
    /// words.
    Failed(SharedString),
    /// Its daemon restarted, as rho-ui expected, but didn't answer again in
    /// time; why the last try failed, in rho's or ssh's words.
    NotBack(SharedString),
    /// Its daemon stopped, as the user asked here or a followed session
    /// heard. rho-ui starts it again only when asked
    /// ([`DaemonAction::Connect`]).
    Stopped,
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
            Some(MachineStatus::Failed(_) | MachineStatus::NotBack(_)) | None => Self::Unreachable,
        }
    }

    /// What its row says beside the label of `machine`.
    pub(crate) fn words(self, machine: &MachineId) -> &'static str {
        match self {
            Self::Connected if machine.is_local() => "this machine",
            Self::Connected => "ssh",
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
    /// Connect again, starting the daemon if none runs: Retry, or Start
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

/// How long rho keeps a session loaded once no client follows it: rho's
/// `UNLOAD_IDLE_AFTER`, 60 s, which `rho daemon run --unload-idle-after`
/// may change. The daemon misses a client no sooner than its link went
/// quiet, so within this of then the session is still loaded, and
/// following it again resumes it rather than replaying it whole.
const LOADED_FOR: Duration = Duration::from_secs(60);

/// How a remote machine's ssh link is down ([`Outage`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Down {
    /// Nothing comes over it, though it is still there, and a fresh one
    /// opens beside it.
    Stalled,
    /// It closed.
    Dropped,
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

/// A remote machine's ssh link that stalled or dropped by itself, while
/// rho-ui dials the machine again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Outage {
    down: Down,
    /// When the link went quiet: nothing came over it since. On the app's
    /// clock, which UI tests drive…
    since: Instant,
    /// …and in wall time, as a laptop's sleep counts, which `Instant`
    /// leaves out on Linux and macOS.
    since_wall: SystemTime,
}

impl Outage {
    /// How long nothing has come over the link, at `now`.
    fn quiet_for(self, now: Instant) -> Duration {
        let wall = SystemTime::now()
            .duration_since(self.since_wall)
            .unwrap_or_default();
        now.saturating_duration_since(self.since).max(wall)
    }

    /// Whether the machine's daemon may have let a session go by `now`,
    /// so that following it again replays it whole ([`LOADED_FOR`]).
    fn may_have_unloaded(self, now: Instant) -> bool {
        self.quiet_for(now) >= LOADED_FOR
    }

    /// What an open session on the machine `label` says of it at `now`,
    /// as `hold` was when the link went down. It promises the session
    /// picks up where it left off only if followed, within [`LOADED_FOR`].
    pub(crate) fn notice(self, label: &str, now: Instant, hold: Hold) -> Notice {
        let quiet = time::running(self.quiet_for(now));
        let (title, what) = match self.down {
            Down::Stalled => (
                format!("Waiting on {label}"),
                format!(
                    "Nothing has come from {label} for {quiet}, so rho-ui is opening a fresh \
                     connection beside the quiet one."
                ),
            ),
            Down::Dropped => (
                format!("Reconnecting to {label}"),
                format!("{label} has been offline for {quiet}, and rho-ui keeps trying."),
            ),
        };
        let then = if hold == Hold::LetGo || self.may_have_unloaded(now) {
            "This session reloads once it's back, and what you send goes then."
        } else {
            "This session picks up where it left off, and what you send goes once it's back."
        };
        Notice {
            title,
            text: format!("{what} {then}"),
        }
    }

    /// The sidebar's line for it, naming the machine `label`:
    /// "Reconnecting to devbox · quiet 6s".
    pub(crate) fn line(self, label: &str, now: Instant) -> String {
        let how = match self.down {
            Down::Stalled => "quiet",
            Down::Dropped => "offline",
        };
        let quiet = time::running(self.quiet_for(now));
        format!("Reconnecting to {label} · {how} {quiet}")
    }
}

/// A machine, and what the views show about its daemon.
#[derive(Debug)]
struct Entry {
    machine: Machine,
    status: MachineStatus,
    /// Its ssh link stalled or dropped, while it connects again.
    outage: Option<Outage>,
    /// Why its daemon refused to list its saved sessions.
    sessions_error: Option<SharedString>,
    /// Why its daemon refused to list its jobs.
    jobs_error: Option<SharedString>,
}

impl Entry {
    fn error_mut(&mut self, listing: Listing) -> &mut Option<SharedString> {
        match listing {
            Listing::Sessions => &mut self.sessions_error,
            Listing::Jobs => &mut self.jobs_error,
        }
    }
}

/// A machine as named beside something on it: its label, after its icon.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MachineTag {
    pub(crate) label: SharedString,
    pub(crate) icon: MachineIcon,
}

/// Every machine rho-ui connects to, this one first, with how each
/// connection is doing: the one record of them the views read.
#[derive(Debug, Default)]
pub(crate) struct Machines {
    list: Vec<Entry>,
}

impl EventEmitter<DaemonAction> for Machines {}

/// What the views say of a daemon that refused rho-ui for its older
/// protocol ([`MachineStatus::OlderDaemon`]).
pub(crate) const OLDER_DAEMON: &str = "Its daemon speaks an older protocol. Restarting it runs \
     the Rho installed there, which connects if it is new enough.";

/// What the views say of a machine whose daemon still refused rho-ui after
/// a restart ([`MachineStatus::OlderRho`]).
pub(crate) const OLDER_RHO: &str =
    "The Rho installed there speaks an older protocol than rho-ui. Update it there to connect.";

/// What the views say of a daemon that refused rho-ui for its newer
/// protocol ([`MachineStatus::NewerDaemon`]).
pub(crate) const NEWER_DAEMON: &str = "Its daemon speaks a newer protocol than rho-ui. Update \
     rho-ui to connect, or restart it if it was updated while it ran.";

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
        Some(MachineStatus::Failed(why)) => Some(format!("Can't reach {label}: {why}")),
        Some(MachineStatus::OlderDaemon { .. }) => Some(format!(
            "Rho on {label} is older than rho-ui: restart its daemon to connect"
        )),
        Some(MachineStatus::OlderRho) => Some(format!(
            "Rho on {label} is older than rho-ui: update it there to connect"
        )),
        Some(MachineStatus::NewerDaemon) => Some(format!(
            "Rho on {label} is newer than rho-ui: update rho-ui to connect"
        )),
        Some(MachineStatus::NotBack(why)) => {
            Some(format!("Rho on {label} didn't come back: {why}"))
        }
        Some(MachineStatus::Stopped) => Some(format!("Rho on {label} is stopped")),
        Some(MachineStatus::Ready { .. }) => None,
    }
}

impl Machines {
    pub(crate) fn iter(&self) -> impl Iterator<Item = &Machine> {
        self.list.iter().map(|entry| &entry.machine)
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
                        sessions_error: None,
                        jobs_error: None,
                    },
                },
            )
            .collect();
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

    /// What `id` is called; its ID once it is gone from the settings.
    pub(crate) fn label(&self, id: &MachineId) -> SharedString {
        self.get(id)
            .map_or_else(|| id.0.clone(), |machine| machine.label.clone())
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
        })
    }

    /// The label and icon of `id` when it is remote: the tag shown where
    /// this machine goes without saying.
    pub(crate) fn remote_tag(&self, id: &MachineId) -> Option<MachineTag> {
        (!id.is_local()).then(|| MachineTag {
            label: self.label(id),
            icon: self.icon(id),
        })
    }

    /// The label of `id` when it is remote, whose agent can't read this
    /// machine's files; see [`crate::composer::ComposerState`].
    pub(crate) fn remote_label(&self, id: &MachineId) -> Option<SharedString> {
        (!id.is_local()).then(|| self.label(id))
    }

    pub(crate) fn status(&self, id: &MachineId) -> Option<&MachineStatus> {
        self.entry(id).map(|entry| &entry.status)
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
            entry.sessions_error = None;
            entry.jobs_error = None;
        }
        changed || outage_ended
    }

    /// Whether `id`'s ssh link is down, and since when.
    pub(crate) fn outage(&self, id: &MachineId) -> Option<Outage> {
        self.entry(id)?.outage
    }

    /// Records that `id`'s ssh link is `down` at `now`, after nothing came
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
                since: now.checked_sub(quiet).unwrap_or(now),
                since_wall: wall.checked_sub(quiet).unwrap_or(wall),
            },
        });
        std::mem::replace(&mut entry.outage, outage) != outage
    }

    /// `id`'s stalled ssh link moves again, or nothing dials the machine
    /// any more. Whether it was down.
    pub(crate) fn end_outage(&mut self, id: &MachineId) -> bool {
        self.entry_mut(id)
            .is_some_and(|entry| entry.outage.take().is_some())
    }

    /// Whether any machine's ssh link is down.
    pub(crate) fn any_outage(&self) -> bool {
        self.list.iter().any(|entry| entry.outage.is_some())
    }

    /// Records why `id`'s daemon refused `listing`, or with `None` that it
    /// listed it. Returns whether that changed.
    pub(crate) fn set_error(
        &mut self,
        id: &MachineId,
        listing: Listing,
        error: Option<SharedString>,
    ) -> bool {
        let Some(slot) = self.entry_mut(id).map(|entry| entry.error_mut(listing)) else {
            return false;
        };
        if *slot == error {
            return false;
        }
        *slot = error;
        true
    }

    /// Each machine with something wrong: its ID, how its connection is
    /// doing, and each listing its daemon refused, with why. A daemon of
    /// another build is something wrong, and so is a link that is down.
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
            let ready = matches!(
                entry.status,
                MachineStatus::Ready {
                    another_build: false,
                    ..
                }
            );
            let fine = ready && entry.outage.is_none() && refused.is_empty();
            (!fine).then_some((&entry.machine.id, &entry.status, refused))
        })
    }
}

/// A session on a machine. Session IDs are only unique within one daemon,
/// and one daemon can be reached as two machines (`local` and `ssh
/// localhost`), so the machine is part of every session's key.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct SessionKey {
    pub(crate) machine: MachineId,
    pub(crate) id: SessionId,
}

impl SessionKey {
    pub(crate) fn new(machine: MachineId, id: SessionId) -> Self {
        Self { machine, id }
    }

    /// For tests: session `id` on this machine.
    #[cfg(test)]
    pub(crate) fn local(id: &str) -> Self {
        Self::new(MachineId::local(), SessionId::from(id))
    }
}

/// `machine-id`, as element IDs use it.
impl fmt::Display for SessionKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}-{}", self.machine, self.id)
    }
}

/// A folder on a machine.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct Place {
    pub(crate) machine: MachineId,
    pub(crate) path: PathBuf,
}

impl Place {
    pub(crate) fn new(machine: MachineId, path: impl Into<PathBuf>) -> Self {
        Self {
            machine,
            path: path.into(),
        }
    }

    /// For tests: `path` on this machine.
    #[cfg(test)]
    pub(crate) fn local(path: impl Into<PathBuf>) -> Self {
        Self::new(MachineId::local(), path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The saved-session listing and the job listing each say why they were
    /// refused; one succeeding never clears or hides the other's reason,
    /// and a new connection starts both over.
    #[test]
    fn each_listing_keeps_its_own_refusal() {
        let remote = RemoteMachine::new("workstation");
        let id = remote.id();
        let mut machines = Machines::default();
        let reach = remote.ssh_reach();
        machines.set(vec![Machine {
            id: id.clone(),
            label: "workstation".into(),
            icon: MachineIcon::Server,
            target: reach.daemon,
            rho: reach.rho,
            clone_folder: SharedString::default(),
        }]);
        let ready = || MachineStatus::Ready {
            version: "3.0.0".into(),
            pid: 7,
            another_build: false,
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

    /// A session rho-ui had let go before its link went down may be
    /// unloaded already, so even a short outage doesn't promise it picks
    /// up where it left off.
    #[test]
    fn a_session_let_go_is_never_promised_a_resume() {
        let now = Instant::now();
        let outage = Outage {
            down: Down::Dropped,
            since: now,
            since_wall: SystemTime::now(),
        };
        let followed = outage.notice("box", now, Hold::Followed).text;
        assert!(
            followed.contains("picks up where it left off"),
            "{followed}"
        );
        let let_go = outage.notice("box", now, Hold::LetGo).text;
        assert!(let_go.contains("reloads once it's back"), "{let_go}");
    }
}
