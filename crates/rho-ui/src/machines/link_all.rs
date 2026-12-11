//! Linking a machine with every machine another is linked with (rho
//! 3.19), as the person ticked them in the Link dialog: once the new
//! machine's link with the one vouching for it reads online, the new
//! machine asks it to (`Daemon::link_all`). One asleep, or that didn't
//! answer, is asked again once a read of the vouching machine's links
//! ([`Machines::read_links`]) finds it online since a time it wasn't asked
//! at: once per time it comes online, however stale a read or slow its
//! answer.
//! What each round makes shows in a toast ([`JoinToast`]).

use std::collections::HashMap;

use gpui_kit::Context;
use rho_ui_core::{
    Daemon, DaemonId, LinkAllOutcome, LinkState, LinkedWith, MeshError, VouchRefusal,
};

use super::joins::JoinToast;
use super::{MachineId, Machines};

/// Linking one machine with the rest, through `via`.
#[derive(Debug)]
pub(crate) struct LinkAll {
    /// The new machine's daemon, which asks.
    daemon: Daemon,
    /// The machine vouching, by its id here and its daemon.
    via: (MachineId, DaemonId),
    /// The machines still to link with, by daemon.
    waiting: HashMap<DaemonId, Waiting>,
    round: Round,
}

/// A machine a link-all still waits on.
#[derive(Debug)]
struct Waiting {
    name: String,
    /// When the vouching machine's link to it last came online, as the
    /// vouching machine said when it was last asked; `None` while it
    /// wasn't online then, or not yet asked.
    asked_online_since: Option<u64>,
}

/// Where a link-all is: the first round asks each machine, the rest only
/// those that came online.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Round {
    First,
    Asking,
    Waiting,
}

/// What a round's answers make of each machine it asked.
enum Came {
    Linked,
    /// Asleep, or didn't answer: asked again once it is online.
    Later,
    /// Not linked, in the daemon's words.
    Refused(String),
}

impl Came {
    fn of(outcome: &LinkAllOutcome) -> Self {
        match outcome {
            LinkAllOutcome::Linked(_)
            | LinkAllOutcome::Refused {
                refusal: VouchRefusal::AlreadyLinked,
                ..
            } => Self::Linked,
            LinkAllOutcome::Refused {
                refusal: VouchRefusal::Unavailable { .. } | VouchRefusal::NoAnswer,
                ..
            } => Self::Later,
            LinkAllOutcome::Refused { message, .. } | LinkAllOutcome::Failed(message) => {
                Self::Refused(message.clone())
            }
        }
    }
}

impl Machines {
    /// Links `newcomer`, whose daemon is `daemon`, with each of `only`,
    /// machines `via` is linked with, by daemon and name, once its link
    /// with `via` reads online.
    pub(crate) fn link_all(
        &mut self,
        (newcomer, daemon): (MachineId, Daemon),
        via: (MachineId, DaemonId),
        only: Vec<(DaemonId, String)>,
        cx: &mut Context<'_, Self>,
    ) {
        let link_all = LinkAll {
            daemon: daemon.clone(),
            via,
            waiting: (only.into_iter())
                .map(|(id, name)| {
                    let waiting = Waiting {
                        name,
                        asked_online_since: None,
                    };
                    (id, waiting)
                })
                .collect(),
            round: Round::First,
        };
        self.link_alls.insert(newcomer.clone(), link_all);
        drop(self.read_links(&newcomer, &daemon, cx));
    }

    /// Asks each link-all that `machine`'s links, just read, concern to go
    /// on: the new machine's own, for its first round, or the vouching
    /// machine's, whose read says who has come online since. So a machine
    /// asleep is asked again at most once a read of the vouching machine.
    pub(super) fn drive_link_all(&mut self, machine: &MachineId, cx: &mut Context<'_, Self>) {
        let concerned: Vec<MachineId> = (self.link_alls.iter())
            .filter(|(newcomer, link_all)| {
                (*newcomer == machine && link_all.round == Round::First)
                    || link_all.via.0 == *machine
            })
            .map(|(newcomer, _)| newcomer.clone())
            .collect();
        for newcomer in concerned {
            self.ask(&newcomer, cx);
        }
    }

    /// Runs a round of `newcomer`'s link-all, if one is due: its link with
    /// the vouching machine is online, and a machine waits that wasn't
    /// asked yet or has come online since it was.
    fn ask(&mut self, newcomer: &MachineId, cx: &mut Context<'_, Self>) {
        // Since when `links` say `peer` is online.
        let online_since = |links: Option<&rho_ui_core::Mesh>, peer: &DaemonId| {
            links?.links.iter().find_map(|link| match link.state {
                LinkState::Online { since, .. } if link.machine == *peer => Some(since),
                _ => None,
            })
        };
        let online = |links, peer| online_since(links, peer).is_some();
        let Some(link_all) = self.link_alls.get(newcomer) else {
            return;
        };
        let (via, via_id) = &link_all.via;
        let was = link_all.round;
        let first = was == Round::First;
        if was == Round::Asking || !online(self.mesh.get(newcomer), via_id) {
            return;
        }
        let via_links = self.mesh.get(via);
        let due: Vec<(DaemonId, Option<u64>)> = (link_all.waiting.iter())
            .map(|(peer, waiting)| (peer, waiting, online_since(via_links, peer)))
            .filter(|(_, waiting, since)| {
                first || since.is_some_and(|since| waiting.asked_online_since != Some(since))
            })
            .map(|(peer, _, since)| (peer.clone(), since))
            .collect();
        if due.is_empty() {
            return;
        }
        let (daemon, via_id) = (link_all.daemon.clone(), via_id.clone());
        if let Some(link_all) = self.link_alls.get_mut(newcomer) {
            link_all.round = Round::Asking;
            for (peer, since) in &due {
                if let Some(waiting) = link_all.waiting.get_mut(peer) {
                    waiting.asked_online_since = *since;
                }
            }
        }
        let due: Vec<DaemonId> = due.into_iter().map(|(peer, _)| peer).collect();
        let newcomer = newcomer.clone();
        cx.spawn(async move |this, cx| {
            let answered = daemon.link_all(&via_id, Some(due)).await;
            let _ = this.update(cx, |this, cx| {
                this.answered(&newcomer, answered, was, cx);
            });
        })
        .detach();
    }

    /// Takes what a round of `newcomer`'s link-all came to, the round
    /// after `was`, says so (the first round always), and reads the links
    /// it changed.
    fn answered(
        &mut self,
        newcomer: &MachineId,
        answered: Result<Vec<LinkedWith>, MeshError>,
        was: Round,
        cx: &mut Context<'_, Self>,
    ) {
        let label = self.label(newcomer);
        let Some(link_all) = self.link_alls.get_mut(newcomer) else {
            return;
        };
        link_all.round = Round::Waiting;
        let daemon = link_all.daemon.clone();
        let each = match answered {
            Ok(each) => each,
            Err(why) => {
                self.link_alls.remove(newcomer);
                let title = format!("Couldn't link {label} with the rest");
                cx.emit(JoinToast::failed(newcomer, title, vec![why.to_string()]));
                return;
            }
        };
        let mut linked = Vec::new();
        let mut refused = Vec::new();
        for with in &each {
            let name = (link_all.waiting.get(&with.machine.id))
                .map_or_else(|| with.machine.name.clone(), |waiting| waiting.name.clone());
            match Came::of(&with.outcome) {
                Came::Linked => {
                    link_all.waiting.remove(&with.machine.id);
                    linked.push(name);
                }
                Came::Later => {}
                Came::Refused(why) => {
                    link_all.waiting.remove(&with.machine.id);
                    refused.push(format!("{name}: {why}"));
                }
            }
        }
        let later: Vec<String> = (link_all.waiting.values())
            .map(|waiting| format!("{} links once it's online.", waiting.name))
            .collect();
        if link_all.waiting.is_empty() {
            self.link_alls.remove(newcomer);
        }
        if was == Round::First || !linked.is_empty() || !refused.is_empty() {
            cx.emit(JoinToast::linked(newcomer, &label, &linked, later, refused));
        }
        drop(self.read_links(newcomer, &daemon, cx));
    }
}
