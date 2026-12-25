//! What the Experimental page says when machines can't be stopped or
//! restored because some of them don't answer.

use gpui_kit::component::{notification::NotificationType, WindowExt as _};
use gpui_kit::{App, SharedString, Window};
use rho_ui_core::shared_setup::{Overview, Reach, Syncing};

use super::{away, names_unread, note, syncs};
use crate::{
    failure::closed_by_tap,
    machines::{Connection, MachineId, Machines, Presence},
    shared_setup::SharedSetup,
    words::listed,
};

/// Why a machine that syncs doesn't answer.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Away {
    Asleep,
    Stopped,
    Unreachable,
    /// It is connected, and still to say whether it syncs.
    Reading,
    /// Its settings can't be read now for another reason, given if known.
    Unread(Option<SharedString>),
}

/// The machines that still sync while none that syncs answers, by why: only
/// one that answers can stop, and tell the others. Rho doesn't say whether
/// one of them was told to stop and hasn't heard of it yet. With them those
/// that are still to say whether they sync, and could tell them then.
#[derive(Debug)]
pub(super) struct NoneAnswers(Vec<(Away, Vec<SharedString>)>);

impl NoneAnswers {
    /// Of `syncing`, those of `overview`; `None` if one of them answers, or
    /// none syncs.
    pub(super) fn of(
        syncing: &[Syncing],
        overview: &Overview,
        setup: &SharedSetup,
        machines: &Machines,
        cx: &App,
    ) -> Option<Self> {
        if syncing.is_empty() || syncing.iter().any(|machine| machine.awake) {
            return None;
        }
        let mut groups: Vec<(Away, Vec<SharedString>)> = Vec::new();
        for machine in syncing {
            let away = Away::of(machine, overview, setup, machines, cx);
            let name = SharedString::from(&machine.name);
            match groups.iter_mut().find(|(known, _)| *known == away) {
                Some((_, names)) => names.push(name),
                None => groups.push((away, vec![name])),
            }
        }
        let unread = names_unread(setup, overview, |id| !syncs(overview, id));
        if !unread.is_empty() {
            match groups.iter_mut().find(|(away, _)| *away == Away::Reading) {
                Some((_, names)) => names.extend(unread),
                None => groups.push((Away::Reading, unread)),
            }
        }
        Some(Self(groups))
    }

    /// What the page says in place of "Synced".
    pub(super) fn status(&self) -> String {
        let said = self.0.iter().map(|(away, names)| {
            let sync = if names.len() == 1 { "syncs" } else { "sync" };
            match (away.said_of(names), away) {
                (Some(said), _) => format!("{said} and still {sync}"),
                // It may have stopped since another said that it syncs.
                (None, Away::Reading) => format!("{}: Reading…", listed(names)),
                (None, Away::Unread(Some(why))) => {
                    format!("{} still {sync}: {why}", listed(names))
                }
                (None, _) => format!("{} still {sync}", listed(names)),
            }
        });
        said.collect::<Vec<_>>().join(". ").replace("…. ", "… ")
    }

    /// Why the switch can't stop them now.
    pub(super) fn why(&self) -> SharedString {
        let mut said: Vec<String> = self
            .0
            .iter()
            .map(|(away, names)| match (away.said_of(names), away) {
                (Some(said), _) => format!("{said}."),
                (None, Away::Unread(Some(why))) => {
                    format!("{}: {}.", listed(names), why)
                }
                (None, _) => format!("{} can't be read now.", listed(names)),
            })
            .collect();
        let waiting_helps = |(away, _): &(Away, _)| !matches!(away, Away::Unread(Some(_)));
        match self.0.as_slice() {
            [(Away::Asleep, names)] if names.len() == 1 => {
                said.push("Try again when it wakes.".to_owned());
            }
            [(Away::Asleep, _)] => said.push("Try again when one wakes.".to_owned()),
            groups if groups.iter().any(waiting_helps) => {
                said.push("Try again later.".to_owned());
            }
            _ => {}
        }
        said.join(" ").into()
    }
}

impl Away {
    fn of(
        syncing: &Syncing,
        overview: &Overview,
        setup: &SharedSetup,
        machines: &Machines,
        cx: &App,
    ) -> Self {
        let id = syncing.machine.clone();
        let id = id.unwrap_or_else(|| MachineId::linked(&syncing.daemon));
        if setup.is_unread(&id) {
            return Self::Reading;
        }
        match machines.presence(&id, Some(&syncing.daemon)) {
            Presence::Asleep(_) => Self::Asleep,
            Presence::Down(Connection::Stopped) => Self::Stopped,
            Presence::UnreachableSince(_) | Presence::Down(Connection::Unreachable) => {
                Self::Unreachable
            }
            Presence::Online | Presence::NoRho | Presence::Down(_) => {
                let mut read = overview.machines().iter();
                let held = read.find(|held| held.id == id && held.reach != Reach::Loading);
                let why = held.and_then(|held| note(overview, held, away(machines, &id, cx)));
                // It goes into a sentence.
                Self::Unread(why.map(|why| why.trim_end_matches('.').to_owned().into()))
            }
        }
    }

    /// That the machines `names` are away like this, if one word says it.
    fn said_of(&self, names: &[SharedString]) -> Option<String> {
        let word = match self {
            Self::Asleep => "asleep",
            Self::Stopped => "stopped",
            Self::Unreachable => "unreachable",
            Self::Reading | Self::Unread(_) => return None,
        };
        let are = if names.len() == 1 { "is" } else { "are" };
        Some(format!("{} {are} {word}", listed(names)))
    }
}

/// Why nothing can be stopped or restored while the machines `names` are
/// still to say whether they sync; `None` if none is.
pub(super) fn unread(names: &[SharedString]) -> Option<SharedString> {
    let away = NoneAnswers(vec![(Away::Reading, names.to_vec())]);
    (!names.is_empty()).then(|| away.why())
}

/// Says `why` they can't be stopped or restored now, in place of what it said before.
pub(super) fn tell(why: &SharedString, window: &mut Window, cx: &mut App) {
    let notice = closed_by_tap(NotificationType::Info, why.clone(), None, |_, _| None);
    window.push_notification(notice.id::<NoneAnswers>(), cx);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Machines away for one reason are named together, and trying again is
    /// advised only where waiting can help.
    #[test]
    fn it_says_why_each_machine_does_not_answer() {
        let update = || Away::Unread(Some("Rho update required".into()));
        for (groups, status, why) in [
            (
                vec![(Away::Asleep, vec!["mac", "lab"])],
                "mac and lab are asleep and still sync",
                "mac and lab are asleep. Try again when one wakes.",
            ),
            (
                vec![(Away::Asleep, vec!["mac"]), (update(), vec!["nuc"])],
                "mac is asleep and still syncs. nuc still syncs: Rho update required",
                "mac is asleep. nuc: Rho update required. Try again later.",
            ),
            (
                vec![(update(), vec!["nuc"])],
                "nuc still syncs: Rho update required",
                "nuc: Rho update required.",
            ),
            (
                vec![(Away::Reading, vec!["lab"]), (Away::Asleep, vec!["mac"])],
                "lab: Reading… mac is asleep and still syncs",
                "lab can't be read now. mac is asleep. Try again later.",
            ),
            (
                vec![(Away::Unread(None), vec!["mac"])],
                "mac still syncs",
                "mac can't be read now. Try again later.",
            ),
        ] {
            let named = groups.into_iter().map(|(away, names)| {
                let names = names.into_iter().map(SharedString::from);
                (away, names.collect())
            });
            let none = NoneAnswers(named.collect());
            assert_eq!(none.status(), status);
            assert_eq!(none.why(), why);
        }
    }
}
