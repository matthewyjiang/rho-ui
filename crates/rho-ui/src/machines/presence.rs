//! Whether a machine is there, as its mark beside its name says it in the
//! sidebar and the new-session picker, as on the Machines page: rho-ui
//! reaches each machine itself, so one it reaches is online; one it can't
//! reach is asleep or unreachable since a time, as a machine linked with it
//! says, or as rho-ui's own link to it does. A linked machine's word needs
//! its daemon's id, which each hello names (rho 3.16): [`KnownDaemons`]
//! keeps the last one each machine named, across runs, so a machine asleep
//! as rho-ui starts is still known.

use std::collections::BTreeMap;

use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, Theme};
use gpui_kit::{App, BorrowAppContext as _, Global, Hsla, Styled as _};
use rho_ui_core::{AwayReason, DaemonId, LinkState};
use web_time::{Duration, SystemTime, UNIX_EPOCH};

use super::{Connection, Entry, MachineId, MachineStatus, Machines};
use crate::design::pill;
use crate::store::{Key, StateDb};
use crate::time;

/// The daemon each machine's hello last named, kept under
/// [`Key::MachineDaemons`] as a line per machine, `machine` then a tab then
/// the daemon's id. A global, loaded at start.
#[derive(Debug)]
pub(crate) struct KnownDaemons {
    by_machine: BTreeMap<MachineId, DaemonId>,
    db: StateDb,
}

impl Global for KnownDaemons {}

impl KnownDaemons {
    pub(crate) fn load(db: &StateDb) -> Self {
        let text = db.get(Key::MachineDaemons).unwrap_or_default();
        Self {
            by_machine: Self::read(&text).collect(),
            db: db.clone(),
        }
    }

    /// Reads what [`Self::record`] writes.
    fn read(text: &str) -> impl Iterator<Item = (MachineId, DaemonId)> + '_ {
        text.lines().filter_map(|line| {
            let (machine, daemon) = line.split_once('\t')?;
            Some((MachineId::remote(machine), DaemonId::new(daemon).ok()?))
        })
    }

    /// Those `connection`'s database keeps, for `rho-ui serve`; none if it
    /// can't be read.
    #[cfg(unix)]
    pub(crate) fn kept(connection: &rusqlite::Connection) -> Vec<(MachineId, DaemonId)> {
        let text = StateDb::kept(connection, Key::MachineDaemons);
        Self::read(&text.ok().flatten().unwrap_or_default()).collect()
    }

    /// The daemon `machine` runs: the one its hello last named, or, for a
    /// machine seen through a link, the one it is.
    pub(crate) fn of(machine: &MachineId, cx: &App) -> Option<DaemonId> {
        machine
            .linked_daemon()
            .or_else(|| cx.try_global::<Self>()?.by_machine.get(machine).cloned())
    }

    /// Every machine whose hello named its daemon, with that daemon.
    pub(crate) fn all(cx: &App) -> Vec<(MachineId, DaemonId)> {
        cx.try_global::<Self>().map_or_default(|known| {
            known
                .by_machine
                .iter()
                .map(|(machine, daemon)| (machine.clone(), daemon.clone()))
                .collect()
        })
    }

    /// Records that `machine`'s hello named `daemon`, or (`None`) named
    /// none or the machine is gone, and saves it.
    pub(crate) fn set(machine: &MachineId, daemon: Option<&DaemonId>, cx: &mut App) {
        if cx.try_global::<Self>().is_some() {
            cx.update_global(|this: &mut Self, _| this.record(machine, daemon));
        }
    }

    /// [`Self::set`]'s record. A daemon is one machine's: the one whose
    /// hello named it last, as the session list keys it, so a machine
    /// reached at a new address, or the same daemon reached as a second
    /// machine, leaves no stale entry behind.
    fn record(&mut self, machine: &MachineId, daemon: Option<&DaemonId>) {
        let before = self.by_machine.clone();
        match daemon {
            Some(daemon) => {
                self.by_machine.retain(|_, known| known != daemon);
                self.by_machine.insert(machine.clone(), daemon.clone());
            }
            None => {
                self.by_machine.remove(machine);
            }
        }
        if self.by_machine == before {
            return;
        }
        let text: Vec<String> = self
            .by_machine
            .iter()
            .map(|(machine, daemon)| format!("{machine}\t{daemon}"))
            .collect();
        self.db.set(Key::MachineDaemons, &text.join("\n"));
    }
}

/// Whether a machine is there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Presence {
    /// rho-ui reaches it, or, for a machine seen through a link
    /// ([`MachineId::linked`]), a machine linked with it does.
    Online,
    /// It said it was going to sleep at this time, as a machine linked with
    /// it says, and has been quiet since.
    Asleep(SystemTime),
    /// Quiet since this time, as rho-ui's own link to it or a machine
    /// linked with it says.
    UnreachableSince(SystemTime),
    /// It answers rho-ui, but no Rho runs there ([`super::Down::NoRho`]).
    NoRho,
    /// rho-ui doesn't reach it, as its connection says, and nothing says
    /// more.
    Down(Connection),
}

impl Presence {
    /// What a link in `state` says of the machine at its far end, if it
    /// says it is there or away. Every surface that shows a link's machine
    /// reads it from here, so none calls a stopped machine asleep.
    pub(crate) fn of_link(state: &LinkState) -> Option<Self> {
        match *state {
            LinkState::Online { .. } => Some(Self::Online),
            LinkState::Asleep {
                since,
                reason: AwayReason::Sleep,
            } => Some(Self::Asleep(at(since))),
            // A daemon that stopped, or went away saying no more, is no
            // machine asleep: it won't wake on its own.
            LinkState::Asleep { since, .. } | LinkState::Unreachable { since } => {
                Some(Self::UnreachableSince(at(since)))
            }
            _ => None,
        }
    }

    /// How long it has been away, as the picker, the Machines page and a
    /// link's details say it: "Asleep since 01:12", "Unreachable since
    /// 00:40", with an earlier day's date for a time before today, or that
    /// no Rho runs there; nothing
    /// while it is there or no time is known.
    pub(crate) fn words(self) -> Option<String> {
        match self {
            Self::Asleep(at) => Some(format!("Asleep since {}", time::day_of(at))),
            Self::UnreachableSince(at) => Some(format!("Unreachable since {}", time::day_of(at))),
            Self::NoRho => Some("Rho isn't running".to_owned()),
            Self::Online | Self::Down(_) => None,
        }
    }

    /// Whether a draft can move to the machine: one rho-ui reaches, or is
    /// connecting to, whose draft's session opens once it connects. Not one
    /// asleep or unreachable: rho-ui opens a draft's session through the
    /// machine's own daemon, and fails at once without it.
    pub(crate) fn takes_drafts(self) -> bool {
        match self {
            Self::Online | Self::Down(Connection::Connected | Connection::Connecting) => true,
            Self::Asleep(_)
            | Self::UnreachableSince(_)
            | Self::NoRho
            | Self::Down(Connection::Stopped | Connection::Outdated | Connection::Unreachable) => {
                false
            }
        }
    }

    pub(crate) fn is_asleep(self) -> bool {
        matches!(self, Self::Asleep(_))
    }

    /// The colour of its dot, for all but [`Self::Asleep`], which a moon
    /// marks: as the Machines page colours a machine's.
    pub(crate) fn color(self, cx: &App) -> Hsla {
        match self {
            Self::Online => cx.theme().success,
            Self::Asleep(_) => cx.theme().muted_foreground,
            Self::UnreachableSince(_) | Self::NoRho => cx.theme().warning,
            Self::Down(connection) => connection.color(cx),
        }
    }
}

/// The moon that says a machine is asleep, after its name.
pub(crate) fn moon(theme: &Theme) -> Icon {
    Icon::new(IconName::Moon)
        .with_size(pill::ICON)
        .text_color(theme.muted_foreground)
}

/// The time `seconds` after the Unix epoch.
fn at(seconds: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(seconds)
}

impl Machines {
    /// Replaces what machine `reporter`'s daemon lists of its machines.
    /// Returns whether that changed.
    pub(crate) fn set_mesh(&mut self, reporter: &MachineId, mesh: rho_ui_core::Mesh) -> bool {
        if self.mesh.get(reporter) == Some(&mesh) {
            return false;
        }
        self.mesh.insert(reporter.clone(), mesh);
        true
    }

    /// Whether machine `id`, whose daemon is `daemon` if rho-ui knows it, is
    /// there. A machine rho-ui reaches is [`Presence::Online`]; else what a
    /// connected machine's link to it says, the latest time first, then
    /// rho-ui's own link, then its connection. Another machine reaching it
    /// makes only a machine seen through a link online: one rho-ui dials
    /// itself and can't reach is down however others reach it.
    /// One whose link dropped a moment ago still reads as online.
    pub(crate) fn presence(&self, id: &MachineId, daemon: Option<&DaemonId>) -> Presence {
        let status = self.status(id);
        let dropped_unsaid = self.entry(id).is_some_and(Entry::dropped_unsaid);
        if dropped_unsaid || matches!(status, Some(MachineStatus::Ready { .. })) {
            return Presence::Online;
        }
        let said = daemon.into_iter().flat_map(|daemon| {
            self.mesh
                .iter()
                // A machine's word is only as good as rho-ui's link to it.
                .filter(|(reporter, _)| {
                    matches!(self.status(reporter), Some(MachineStatus::Ready { .. }))
                })
                .flat_map(|(_, mesh)| &mesh.links)
                .filter(move |link| link.machine == *daemon)
                .map(|link| &link.state)
        });
        let heard: Vec<Presence> = said.filter_map(Presence::of_link).collect();
        // One machine that reaches it is enough; else the latest word.
        if heard.contains(&Presence::Online) {
            if id.linked_daemon().is_some() {
                return Presence::Online;
            }
        } else if let Some(latest) = heard.into_iter().max_by_key(|&presence| since(presence)) {
            return latest;
        }
        match self.outage(id) {
            Some(outage) if outage.down() == super::Down::NoRho => Presence::NoRho,
            Some(outage) => Presence::UnreachableSince(outage.since()),
            None => Presence::Down(Connection::of(status)),
        }
    }
}

/// When `presence` began, for one that says.
fn since(presence: Presence) -> SystemTime {
    match presence {
        Presence::Asleep(at) | Presence::UnreachableSince(at) => at,
        Presence::Online | Presence::NoRho | Presence::Down(_) => UNIX_EPOCH,
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::{SharedString, WindowVisibility};
    use web_time::Instant;

    use super::super::{Down, Keychain, Machine, MachineIcon, RemoteMachine, Serves};
    use super::*;

    fn machine(name: &str) -> Machine {
        let remote = RemoteMachine::new(name);
        let targets = remote.targets(&Keychain::Os);
        Machine {
            id: remote.id(),
            label: name.into(),
            icon: MachineIcon::Server,
            target: targets.daemon,
            rho: targets.rho,
            clone_folder: SharedString::default(),
        }
    }

    /// The workstation, which rho-ui reaches, says of the mac, whose daemon
    /// is `mac`, that their link is in `state`.
    fn reported(mac: &DaemonId, state: LinkState) -> Machines {
        let mut machines = Machines::default();
        machines.set(vec![machine("workstation"), machine("mac")]);
        let workstation = MachineId::remote("workstation");
        machines.set_status(
            &workstation,
            MachineStatus::Ready {
                version: "3.16.0".into(),
                fit: super::super::Fit::Fits,
                serves: Serves::Host,
                updates_rho: true,
                keeps_order: rho_ui_core::KeepsOrder::Always,
            },
        );
        let mac_link = rho_ui_core::MachineLink {
            machine: mac.clone(),
            name: "mac".to_owned(),
            state,
            update_here: false,
            path: None,
            may_here: rho_ui_core::Grant::default(),
            may_there: None,
            vouch_accepted: None,
        };
        let mesh = rho_ui_core::Mesh {
            links: vec![mac_link],
            ..rho_ui_core::Mesh::default()
        };
        machines.set_mesh(&workstation, mesh);
        machines
    }

    /// Another machine reaching the mac says nothing of whether rho-ui can
    /// start a session there; its saying the mac is asleep says why rho-ui
    /// can't. A machine seen only through the link is there while the link
    /// is up.
    #[test]
    fn a_link_explains_a_machine_rho_ui_cant_reach_but_doesnt_reach_it() {
        let daemon = DaemonId::new("00000000-0000-4000-8000-000000000002").expect("a UUID");
        let mac = MachineId::remote("mac");
        let online = LinkState::Online {
            since: 1,
            rtt_ms: None,
        };
        let machines = reported(&daemon, online);
        let unknown = DaemonId::new("00000000-0000-4000-8000-000000000009").expect("a UUID");
        assert_eq!(
            machines.label(&MachineId::linked(&unknown)),
            "another machine",
            "a daemon's ID is no name"
        );
        assert!(matches!(
            machines.presence(&mac, Some(&daemon)),
            Presence::Down(_)
        ));
        let seen = MachineId::linked(&daemon);
        assert_eq!(machines.presence(&seen, Some(&daemon)), Presence::Online);
        assert_eq!(machines.label(&seen), "mac");

        let asleep = LinkState::Asleep {
            since: 60,
            reason: AwayReason::Sleep,
        };
        let machines = reported(&daemon, asleep);
        assert_eq!(
            machines.presence(&mac, Some(&daemon)),
            Presence::Asleep(at(60))
        );

        // A daemon that stopped won't wake on its own.
        let stopping = LinkState::Asleep {
            since: 60,
            reason: AwayReason::Stopping,
        };
        let machines = reported(&daemon, stopping);
        assert_eq!(
            machines.presence(&mac, Some(&daemon)),
            Presence::UnreachableSince(at(60))
        );
    }

    /// A machine whose link dropped a moment ago still reads as there, until
    /// the views say its link is down.
    #[test]
    fn a_machine_is_there_until_its_outage_is_said() {
        let mut machines = Machines::default();
        machines.set(vec![machine("mac")]);
        let mac = MachineId::remote("mac");
        machines.set_status(&mac, MachineStatus::Connecting);
        machines.link_down(&mac, Down::Dropped, Instant::now(), Duration::ZERO);
        assert_eq!(machines.presence(&mac, None), Presence::Online);
        while !machines.count_outages(WindowVisibility::Visible) {}
        assert!(matches!(
            machines.presence(&mac, None),
            Presence::UnreachableSince(_)
        ));
    }

    /// A daemon is the machine's whose hello named it last: the same daemon
    /// reached as a second machine takes it from the first, which keeps
    /// nothing stale to fold sessions under, as the session list keys it.
    #[test]
    fn a_daemon_is_one_machines() {
        let db = StateDb::in_memory();
        let mut known = KnownDaemons::load(&db);
        let daemon = DaemonId::new("00000000-0000-4000-8000-000000000002").expect("a UUID");
        let (mac, loopback) = (MachineId::remote("mac"), MachineId::remote("loopback"));
        known.record(&mac, Some(&daemon));
        known.record(&loopback, Some(&daemon));
        let reloaded = KnownDaemons::load(&db);
        assert_eq!(reloaded.by_machine.get(&loopback), Some(&daemon));
        assert_eq!(reloaded.by_machine.get(&mac), None);
    }
}
