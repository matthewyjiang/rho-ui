//! The top-most listed starter represents its family. Family activity sets
//! its shelf and rank; the inline summary counts all its descendants, as in
//! Agents. A delegated subagent never gets its own sidebar row. A subagent
//! whose parent is missing counts nowhere.

use std::collections::{HashMap, HashSet};

use crate::{Kind, SessionKey};

use super::{
    shelf::{self, Shelf},
    Activity, Attention, Item, Passes, Row, SessionList,
};

/// Sort keys for a session, alone or representing its family.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Rank {
    pub(super) updated: i64,
    pub(super) attention: Attention,
}

/// Where a row sits in the list, as of the last rebuild.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Family {
    /// On its own, over the sessions it started if any, with what the
    /// family comes to.
    Top(FamilyMarks),
    /// Started under the top-most session in its family. The family rests
    /// on shelf `rest` (`FamilyMarks::rest`).
    Started {
        /// Where the family is when none of it is busy.
        rest: Shelf,
    },
    /// A subagent whose parent the list doesn't hold, with all under it:
    /// it counts nowhere.
    Hidden,
}

/// What a top row's family, the row and the sessions under it, comes to:
/// worked out once a rebuild, it places, dates and ranks the family, and
/// says what moves its row offers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FamilyMarks {
    rank: Rank,
    /// Any session of it is busy, which keeps it active.
    pub busy: bool,
    /// Where it is when none of it is busy: by its starter's mark and its
    /// newest activity, or for an MCP holder by its sessions' shelves.
    pub(super) rest: Shelf,
    /// The starter has a saved session to move, its own or a holder's child.
    movable: bool,
}

/// What the agents represented by a session are doing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    /// Every child that shows.
    pub agents: usize,
    /// Those that wait for the user.
    pub waiting: usize,
    /// Those that are Done.
    pub done: usize,
    /// Those that work.
    pub working: usize,
}

#[derive(Debug, Default)]
pub(super) struct Agents {
    counts: Counts,
    only_request: Option<SessionKey>,
    indirect: HashSet<SessionKey>,
}

impl Agents {
    fn add(&mut self, row: &Row) {
        self.counts.agents += 1;
        match row.attention() {
            Attention::Asks => {
                self.counts.waiting += 1;
                self.only_request = (self.counts.waiting == 1).then(|| row.id.clone());
            }
            Attention::Done if !row.away() => self.counts.done += 1,
            Attention::Runs
                if matches!(
                    row.activity,
                    Activity::Working(_) | Activity::Asking | Activity::Queued(_)
                ) =>
            {
                self.counts.working += 1;
            }
            Attention::Rests | Attention::Done | Attention::Runs => {}
        }
    }
}

/// Whether the Leads header or a lead's done line shows what it heads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fold {
    /// The user opened it.
    Open,
    /// The user hasn't opened it, or closed it again.
    Closed,
    /// Held open: the user can't close it.
    Showing,
}

impl Row {
    /// A holder offers a group move on its least shelved family's shelf.
    /// Pins are outside group moves, including their entire families.
    fn include(&mut self, session: &Row) {
        if session.pinned.is_some() {
            return;
        }
        let Family::Top(marks) = &mut self.family else {
            return;
        };
        marks.busy |= session.busy();
        if super::slot(session.shelf) < super::slot(self.shelf) {
            self.shelf = session.shelf;
            marks.movable = false;
        }
        marks.rest = self.shelf;
        marks.movable |= session.shelf == self.shelf && session.saved;
    }
    /// Whether it is busy, or for a starter, whether any of its family is,
    /// as of the last rebuild. Its row offers no move then, nor Delete.
    pub fn busy(&self) -> bool {
        match self.family {
            Family::Top(marks) => marks.busy,
            Family::Started { .. } | Family::Hidden => !self.activity.is_idle(),
        }
    }

    /// The shelf it would be on by itself as of `now`, as a session under a
    /// family whose shelf at rest is `rest`, when that is Settled or Snoozed
    /// and not `rest`: settled or snoozed apart from its family, as rho
    /// settles a session once its last linked pull request merges. One
    /// settled with a settled family, or snoozed with a snoozed one, isn't.
    pub(super) fn apart_from(&self, rest: Shelf, now: i64) -> Option<Shelf> {
        if !self.activity.is_idle() {
            return None;
        }
        Some(shelf::shelf(self.mark, self.updated, now))
            .filter(|&own| own != Shelf::Active && own != rest)
    }

    /// Whether it is settled or snoozed apart from an active family: it
    /// doesn't rank the family or count as wanting the user.
    pub fn away(&self) -> bool {
        self.shelf == Shelf::Active && self.apart.is_some()
    }

    /// Whether a move has a saved session to mark. A holder has no session
    /// of its own and moves only the children on its current shelf.
    pub fn movable(&self) -> bool {
        match self.family {
            Family::Top(marks) => marks.movable,
            Family::Started { .. } | Family::Hidden => self.saved,
        }
    }

    /// Whether it counts, and but for a subagent shows in the list: all
    /// but a subagent whose parent the list doesn't hold.
    pub fn listed(&self) -> bool {
        self.family != Family::Hidden
    }

    /// What a lead's card counts of a session. A lead reads its sessions'
    /// results itself, so one of those that is Done rests there. Its own
    /// row still says Done. What ranks a lead is narrower: see
    /// [`Families::marks`].
    pub(super) fn attention_under(&self, starter: Kind) -> Attention {
        match (starter, self.attention()) {
            (Kind::Lead, Attention::Done) => Attention::Rests,
            (_, attention) => attention,
        }
    }
}

/// Session families as of one rebuild. Holders are not sessions, so each
/// session of theirs is the root of its own family.
pub(super) struct Families {
    parents: Vec<Option<usize>>,
    starters: Vec<Option<usize>>,
    members: HashMap<usize, Vec<usize>>,
}

impl Families {
    /// Works out who started whom among `rows`.
    pub(super) fn of(rows: &[Row]) -> Self {
        let links: Vec<_> = rows.iter().map(|row| (&row.id, row.parent_id())).collect();
        let parents = parents(&links);
        let starters = starters(&parents);
        let mut members: HashMap<usize, Vec<usize>> = HashMap::new();
        for (ix, starter) in starters.iter().enumerate() {
            if let Some(starter) = *starter {
                members.entry(starter).or_default().push(ix);
            }
        }
        Self {
            parents,
            starters,
            members,
        }
    }

    /// The top-most starter of row `ix`, if any.
    pub(super) fn starter(&self, ix: usize) -> Option<usize> {
        self.starters[ix]
    }

    /// The members of the family headed by row `ix`, newest first.
    pub(super) fn members(&self, ix: usize) -> &[usize] {
        self.members.get(&ix).map_or(&[][..], Vec::as_slice)
    }

    /// The marks of top row `top`'s family as of `now`, from what its rows
    /// do, are Done and watch as they stand. One settled or snoozed apart
    /// from it ([`Row::apart`]) presses on nothing: on the active shelf,
    /// where alone the family ranks, it is away. A lead reads its
    /// sessions' results itself, so it ranks by its own attention and date,
    /// but for one of its sessions that wants the person ([`Attention::Asks`]).
    /// Running ranks it as at rest: its sessions wake it whenever they
    /// report, and it would sink at each.
    pub(super) fn marks(&self, rows: &[Row], top: usize, now: i64) -> FamilyMarks {
        let starter = &rows[top];
        let members = || self.members(top).iter().map(|&ix| &rows[ix]);
        let updated = members()
            .map(|row| row.updated)
            .fold(starter.updated, i64::max);
        let busy = !starter.activity.is_idle() || members().any(|row| !row.activity.is_idle());
        let rest = shelf::shelf(starter.mark, updated, now);
        let mut pressing = members()
            .filter(|row| row.apart_from(rest, now).is_none())
            .map(Row::attention);
        let (attention, ranked) = match starter.kind {
            Kind::Session => (pressing.fold(starter.attention(), Ord::min), updated),
            Kind::Lead => {
                let asks = pressing.any(|pressed| pressed == Attention::Asks);
                let own = match starter.attention() {
                    Attention::Runs => Attention::Rests,
                    own => own,
                };
                (if asks { Attention::Asks } else { own }, starter.updated)
            }
        };
        FamilyMarks {
            rank: Rank {
                updated: ranked,
                attention,
            },
            busy,
            rest,
            movable: starter.saved,
        }
    }
}

impl SessionList {
    /// Opens or closes the done line ([`super::DoneLine`]) on a lead's card.
    pub fn toggle_settled(&mut self, starter: &SessionKey) {
        if !self.open_settled.remove(starter) {
            self.open_settled.insert(starter.clone());
        }
    }

    /// Puts session `id` on screen, or none.
    pub fn set_on_screen(&mut self, id: Option<&SessionKey>) {
        self.on_screen = id.cloned();
        self.representative = None;
    }

    /// The sessions a move of `id` marks, itself first: those of the
    /// family it heads, each one the daemon lists as saved, so they stay
    /// where the family was put if they lose their starter. The daemon
    /// keeps no mark for a session it has saved nothing of, such as a
    /// running subagent's; under its starter that one moves with it
    /// anyway. One settled or snoozed apart from the family
    /// ([`Row::away`]) keeps its own mark. A session under a starter heads
    /// none, so a move of it, as its row's Settle, marks it alone. A holder
    /// moves only its children: its key must never reach a daemon.
    pub fn family(&self, id: &SessionKey) -> Vec<SessionKey> {
        self.row(id)
            .filter(|row| row.saved)
            .map(|row| row.id.clone())
            .into_iter()
            .chain(self.moved_with(id))
            .collect()
    }

    /// The sessions under `starter` that a pin of it brings back, as
    /// Restore would: those [`Self::family`] marks when the family rests
    /// snoozed, which were snoozed with it. None otherwise: an active
    /// family's are where they are, and in a settled family one settled
    /// with it can't be told apart from one rho settled on its own when its
    /// pull request merged.
    pub fn pinned_with(&self, starter: &SessionKey) -> Vec<SessionKey> {
        let snoozed = self.row(starter).is_some_and(
            |row| matches!(row.family, Family::Top(marks) if marks.rest == Shelf::Snoozed),
        );
        if snoozed {
            self.moved_with(starter)
        } else {
            Vec::new()
        }
    }

    /// The sessions under `starter` that a move of it marks; see
    /// [`Self::family`].
    fn moved_with(&self, starter: &SessionKey) -> Vec<SessionKey> {
        let holder = self.holders.get(starter);
        let families = Families::of(&self.rows);
        self.rows
            .iter()
            .enumerate()
            .filter(|(_, row)| row.saved && row.apart.is_none())
            .filter(|(ix, row)| {
                let top = families.starter(*ix);
                if let Some(holder) = holder {
                    let root = &self.rows[top.unwrap_or(*ix)];
                    root.parent_id() == Some(starter)
                        && root.pinned.is_none()
                        && root.saved
                        && row.shelf == holder.shelf
                        && !row.is_delegated()
                } else {
                    top.is_some_and(|top| self.rows[top].id == *starter)
                }
            })
            .map(|(_, row)| row.id.clone())
            .collect()
    }

    /// The session on screen, as [`Self::set_on_screen`] last said.
    pub fn on_screen(&self) -> Option<&SessionKey> {
        self.on_screen.as_ref()
    }

    /// Summarize the same sessions as Agents, regardless of whether
    /// search or a filter also gives them their own rows.
    pub(super) fn summarize(&mut self, families: &Families) {
        self.agents.clear();
        self.representative = None;
        self.open_settled.retain(|id| {
            self.rows
                .iter()
                .any(|row| row.kind == Kind::Lead && row.id == *id)
        });
        for (ix, row) in self.rows.iter().enumerate().filter(|(_, row)| row.listed()) {
            if let Some(parent) = families.parents[ix] {
                if self.is_on_screen(ix) {
                    let shown = |index| {
                        self.items.iter().any(
                            |item| matches!(*item, Item::Session(i) | Item::Shelved(i) if i == index),
                        )
                    };
                    self.representative = families
                        .starter(ix)
                        .filter(|&top| shown(top) && !shown(ix))
                        .map(|top| self.rows[top].id.clone());
                }
                let starter = &self.rows[parent];
                if starter.kind == Kind::Session {
                    self.agents.entry(starter.id.clone()).or_default().add(row);
                }
                if let Some(top) = families.starter(ix).filter(|&top| top != parent) {
                    let root = &self.rows[top];
                    if root.kind == Kind::Session {
                        let agents = self.agents.entry(root.id.clone()).or_default();
                        agents.indirect.insert(row.id.clone());
                        agents.add(row);
                    }
                }
            } else if let Some(holder) = row.parent_id().and_then(|id| self.holders.get_mut(id)) {
                holder.include(row);
            }
        }
    }

    /// A top ordinary session represents all descendants in Agents, so a
    /// request under a hidden child stays reachable. Other sessions list
    /// their direct children; leads have their own tree.
    pub fn agents_of<'a>(&'a self, id: &'a SessionKey) -> impl Iterator<Item = &'a Row> + 'a {
        let agents = self.agents.get(id);
        self.rows().filter(move |row| {
            row.parent_id() == Some(id)
                || agents.is_some_and(|group| group.indirect.contains(&row.id))
        })
    }

    /// The activity of [`Self::agents_of`] at the last rebuild. None for
    /// leads and sessions without children.
    pub fn agent_counts(&self, id: &SessionKey) -> Option<Counts> {
        self.agents.get(id).map(|agents| agents.counts)
    }

    /// The only agent that needs the user, if exactly one does.
    pub fn only_request(&self, id: &SessionKey) -> Option<&SessionKey> {
        self.agents.get(id)?.only_request.as_ref()
    }

    /// Whether this row is on screen or represents a child without a row.
    pub fn represents_on_screen(&self, row: &Row) -> bool {
        self.on_screen() == Some(&row.id) || self.representative.as_ref() == Some(&row.id)
    }

    /// A row's place on its shelf, or none if it doesn't show. Active
    /// leads own their workstreams even during a search. Other sessions
    /// stand for their families until a search or filter lists each match.
    pub(super) fn rank(&self, ix: usize, families: &Families, passes: &[Passes]) -> Option<Rank> {
        let row = &self.rows[ix];
        if !row.listed() || row.is_delegated() {
            return None;
        }
        let top = families.starter(ix).unwrap_or(ix);
        let starter = &self.rows[top];
        let Family::Top(marks) = starter.family else {
            return None;
        };
        if starter.kind == Kind::Lead && starter.shelf == Shelf::Active {
            if ix != top {
                return None;
            }
            let shows_child = |&child: &usize| {
                let child_row = &self.rows[child];
                !child_row.is_delegated()
                    && passes[child].filter
                    && (passes[child].search || passes[ix].search)
                    && (!child_row.away() || !self.query.is_empty() || self.is_on_screen(child))
            };
            return (passes[ix].both() || families.members(ix).iter().any(shows_child))
                .then_some(marks.rank);
        }
        if self.query.is_empty() && self.filter.is_empty() {
            return (ix == top).then_some(marks.rank);
        }
        passes[ix].both().then(|| Rank {
            attention: row.attention(),
            updated: row.updated,
        })
    }

    /// Where a lead's done line is when nothing holds it open.
    pub(super) fn settled_fold(&self, top: usize) -> Fold {
        if self.open_settled.contains(&self.rows[top].id) {
            Fold::Open
        } else {
            Fold::Closed
        }
    }

    /// Whether row `ix` is the session on screen.
    pub(super) fn is_on_screen(&self, ix: usize) -> bool {
        self.on_screen() == Some(&self.rows[ix].id)
    }
}

/// A missing parent ends a family; loops stand on their own. Keys include
/// the machine, so the same session id on another machine doesn't link.
fn parents(rows: &[(&SessionKey, Option<&SessionKey>)]) -> Vec<Option<usize>> {
    let index: HashMap<&SessionKey, usize> = rows
        .iter()
        .enumerate()
        .map(|(ix, &(id, _))| (id, ix))
        .collect();
    rows.iter()
        .map(|(_, parent)| parent.and_then(|id| index.get(id).copied()))
        .collect()
}

fn starters(parents: &[Option<usize>]) -> Vec<Option<usize>> {
    (0..parents.len())
        .map(|ix| {
            let mut seen = HashSet::from([ix]);
            let mut top = None;
            let mut next = parents[ix];
            while let Some(up) = next {
                if !seen.insert(up) {
                    return None;
                }
                top = Some(up);
                next = parents[up];
            }
            top
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::{collections::HashSet, path::Path};

    use web_time::Instant;

    use super::*;
    use crate::{
        session_list::{
            tests::{ended, here, id, job, mark, rebuild, saved, shown},
            Filter, JobSession, SavedSession,
        },
        Child, JobActivity, MachineId, Place, RunEnd, SessionMark,
    };

    /// A saved session that session `parent` started.
    fn started(text: &str, title: &str, updated: i64, parent: &str) -> SavedSession {
        SavedSession {
            parent: Some(id(parent)),
            ..saved(text, Some(title), updated)
        }
    }

    /// A move of a family asks the daemon to mark the sessions it has
    /// saved, not one it only runs, which it would refuse, nor one settled
    /// on its own while the family is elsewhere, which a snooze's end or a
    /// restore would bring back. A pin brings back the same sessions of a
    /// snoozed family, and none of an active or a settled one.
    #[test]
    fn a_move_marks_the_family_sessions_the_daemon_has_saved() {
        let mut list = SessionList::default();
        let merged = SavedSession {
            mark: Some(SessionMark::Done { at: 2 }),
            ..started("w0", "Merge", 2, "lead")
        };
        let sessions = vec![
            started("w1", "Write", 4, "lead"),
            saved("lead", None, 3),
            merged,
        ];
        list.set_saved(&here(), sessions);
        let running = JobSession {
            parent: Some(id("lead")),
            ..job("w2", JobActivity::Working, None)
        };
        list.set_jobs(&here(), vec![running], Instant::now(), 5);
        rebuild(&mut list, 5);
        assert_eq!(list.family(&id("lead")), [id("lead"), id("w1")]);
        assert!(list.pinned_with(&id("lead")).is_empty(), "active");

        // Snoozed as it was moved, the family's Restore, or its pin, leaves
        // Merge out.
        list.set_jobs(&here(), Vec::new(), Instant::now(), 6);
        for snoozed in ["lead", "w1"] {
            mark(&mut list, snoozed, SessionMark::Snoozed { until: 100 });
        }
        rebuild(&mut list, 6);
        assert_eq!(list.family(&id("lead")), [id("lead"), id("w1")]);
        assert_eq!(list.pinned_with(&id("lead")), [id("w1")]);

        // Settled, Write reads as Merge does.
        for settled in ["lead", "w1"] {
            mark(&mut list, settled, SessionMark::Done { at: 7 });
        }
        rebuild(&mut list, 7);
        assert!(list.pinned_with(&id("lead")).is_empty(), "settled");
    }

    #[test]
    fn a_family_starts_at_the_top_most_starter_the_list_holds() {
        let there = SessionKey::new(MachineId::remote("box"), "lead".into());
        // Each row's session, and the session that started it.
        let table: [(&str, Option<&str>, Option<usize>); 8] = [
            ("lead", None, None),
            ("mid", Some("lead"), Some(0)),
            // Two levels down, it still belongs to the top.
            ("leaf", Some("mid"), Some(0)),
            // Its starter isn't listed.
            ("orphan", Some("gone"), None),
            // Parents that loop, or run into a loop: each on its own.
            ("a", Some("b"), None),
            ("b", Some("a"), None),
            ("tail", Some("a"), None),
            ("own", Some("own"), None),
        ];
        let keys: Vec<(SessionKey, Option<SessionKey>)> = table
            .iter()
            .map(|&(id, parent, _)| (SessionKey::local(id), parent.map(SessionKey::local)))
            .chain([(SessionKey::local("far"), Some(there))])
            .collect();
        let rows: Vec<_> = keys
            .iter()
            .map(|(id, parent)| (id, parent.as_ref()))
            .collect();
        let expected: Vec<_> = table
            .iter()
            .map(|&(_, _, starter)| starter)
            // The same session ID on another machine is another session.
            .chain([None])
            .collect();
        assert_eq!(starters(&parents(&rows)), expected);
    }

    /// A session's children are those it started itself, not those they
    /// started in turn, which share the same top row; a starter
    /// another session started has its own.
    #[test]
    fn children_of_lists_only_the_sessions_a_session_started_itself() {
        let mut list = SessionList::default();
        list.set_saved(
            &here(),
            vec![
                started("leaf", "Check", 5, "w1"),
                started("w2", "Test", 4, "lead"),
                started("w1", "Write", 3, "lead"),
                saved("lead", Some("Lead"), 2),
            ],
        );
        let table: [(&str, &[&str]); 2] = [("lead", &["w2", "w1"]), ("w1", &["leaf"])];
        for (starter, expected) in table {
            let got: Vec<SessionKey> = list
                .children_of(&id(starter))
                .map(|row| row.id.clone())
                .collect();
            let expected: Vec<SessionKey> = expected.iter().copied().map(id).collect();
            assert_eq!(got, expected, "started by {starter}");
        }

        // The top session represents even the grandchild that's waiting.
        let root = id("lead");
        let waiting = |text| job(text, JobActivity::Waiting, None);
        list.set_jobs(&here(), vec![waiting("leaf")], Instant::now(), 6);
        rebuild(&mut list, 6);
        assert_eq!(list.only_request(&root), Some(&id("leaf")));
        list.set_jobs(
            &here(),
            vec![waiting("leaf"), waiting("w2")],
            Instant::now(),
            7,
        );
        rebuild(&mut list, 7);
        assert_eq!(list.only_request(&root), None);
        assert_eq!(
            list.agent_counts(&root),
            Some(Counts {
                agents: 3,
                waiting: 2,
                ..Counts::default()
            })
        );
        let agents: Vec<_> = list
            .agents_of(&root)
            .map(|row| row.id.id.as_str())
            .collect();
        assert_eq!(agents, ["leaf", "w2", "w1"]);
    }

    /// A family ranks by its newest activity and most pressing session.
    /// Its summary changes as jobs start or finish, including a job that
    /// the saved list doesn't know about yet.
    #[test]
    fn a_family_lives_on_its_starters_shelf_and_a_busy_member_keeps_it_active() {
        let mut list = SessionList::default();
        list.set_saved(
            &here(),
            vec![
                saved("other", Some("Other"), 6),
                started("w2", "Test", 5, "lead"),
                started("w1", "Write", 4, "lead"),
                saved("solo", Some("Solo"), 4),
                saved("lead", Some("Lead"), 3),
            ],
        );
        // At rest, the family sits by its newest session, over Solo.
        rebuild(&mut list, 10);
        assert_eq!(shown(&list), ["Other", "Lead", "Solo"]);
        mark(&mut list, "lead", SessionMark::Done { at: 10 });
        mark(&mut list, "solo", SessionMark::Done { at: 10 });
        rebuild(&mut list, 10);
        assert_eq!(shown(&list), ["Other", "~", "[Settled 2]"]);
        list.toggle(Shelf::Settled);
        rebuild(&mut list, 10);
        // Newer than Solo by its newest session, though Lead itself isn't.
        assert_eq!(shown(&list)[3..], ["Lead", "Solo"]);

        let asks = JobSession {
            parent: Some(id("lead")),
            ..job("w3", JobActivity::Waiting, None)
        };
        let writes = job("w1", JobActivity::Working, None);
        list.set_jobs(&here(), vec![asks, writes], Instant::now(), 11);
        rebuild(&mut list, 11);
        assert_eq!(shown(&list), ["Lead", "Other", "~", "[Settled 1]", "Solo"]);
        assert_eq!(
            list.agent_counts(&id("lead")),
            Some(Counts {
                agents: 3,
                waiting: 1,
                working: 1,
                done: 0
            })
        );
        assert_eq!(list.only_request(&id("lead")), Some(&id("w3")));

        // Write's turn ends off screen while Test works: the line counts
        // both, and Done ranks the family over Other at rest.
        let testing = || job("w2", JobActivity::Working, None);
        list.set_seen(&here(), ended(&["w1"]));
        list.set_jobs(&here(), vec![testing()], Instant::now(), 12);
        rebuild(&mut list, 12);
        assert_eq!(shown(&list)[..2], ["Lead", "Other"]);
        assert_eq!(
            list.agent_counts(&id("lead")),
            Some(Counts {
                agents: 2,
                working: 1,
                done: 1,
                waiting: 0
            })
        );
        assert_eq!(list.only_request(&id("lead")), None);

        let ask = |text: &str| JobSession {
            parent: Some(id("lead")),
            ..job(text, JobActivity::Waiting, None)
        };
        list.set_jobs(&here(), vec![ask("w1"), ask("w2")], Instant::now(), 13);
        rebuild(&mut list, 13);
        assert_eq!(list.agent_counts(&id("lead")).expect("agents").waiting, 2);
        assert_eq!(list.only_request(&id("lead")), None);
    }

    /// A session settled apart from the active family is still reachable
    /// through Agents and search but its Done doesn't rank the family.
    #[test]
    fn settled_children_remain_accessible_without_pressing_the_family() {
        let mut list = SessionList::default();
        let snoozed = SavedSession {
            mark: Some(SessionMark::Snoozed { until: 200 }),
            ..started("w3", "Review", 25, "lead")
        };
        list.set_saved(
            &here(),
            vec![
                saved("other", Some("Other"), 80),
                snoozed,
                started("w2", "Test", 20, "lead"),
                started("w1", "Write", 10, "lead"),
                saved("lead", Some("Lead"), 5),
            ],
        );
        // Test's turn ends off screen, then its pull request merges.
        let testing = || job("w2", JobActivity::Working, None);
        list.set_jobs(&here(), vec![testing()], Instant::now(), 60);
        list.set_seen(&here(), ended(&["w2"]));
        list.set_jobs(&here(), Vec::new(), Instant::now(), 60);
        mark(&mut list, "w2", SessionMark::Done { at: 70 });
        rebuild(&mut list, 100);
        assert_eq!(shown(&list), ["Other", "Lead"]);
        assert_eq!(
            list.agent_counts(&id("lead")),
            Some(Counts {
                agents: 3,
                ..Counts::default()
            })
        );
        let active: Vec<&str> = list
            .rows()
            .filter(|row| row.shelf == Shelf::Active && !row.away())
            .map(|row| row.id.id.as_str())
            .collect();
        assert_eq!(active, ["other", "w1", "lead"]);

        list.set_query("test");
        rebuild(&mut list, 100);
        assert_eq!(shown(&list), ["Test"]);
        list.set_query("");
        rebuild(&mut list, 200);
        assert_eq!(list.family(&id("lead")), [id("lead"), id("w3"), id("w1")]);
        list.set_jobs(&here(), vec![testing()], Instant::now(), 210);
        list.set_jobs(&here(), Vec::new(), Instant::now(), 211);
        rebuild(&mut list, 211);
        assert_eq!(shown(&list), ["Lead", "Other"]);

        // Test merges again, and Lead settles.
        mark(&mut list, "w2", SessionMark::Done { at: 300 });
        mark(&mut list, "lead", SessionMark::Done { at: 300 });
        list.toggle(Shelf::Settled);
        rebuild(&mut list, 300);
        assert_eq!(shown(&list)[2..], ["[Settled 1]", "Lead"]);
        list.set_query("test");
        rebuild(&mut list, 300);
        assert_eq!(shown(&list), ["[Settled 1]", "Test"]);
        list.set_query("");

        // Snoozed together, then woken by Write's turn.
        for snoozed in ["lead", "w1", "w2", "w3"] {
            mark(&mut list, snoozed, SessionMark::Snoozed { until: 1000 });
        }
        let writes = job("w1", JobActivity::Working, None);
        list.set_jobs(&here(), vec![writes], Instant::now(), 310);
        rebuild(&mut list, 310);
        assert_eq!(shown(&list), ["Lead", "Other"]);
        assert_eq!(
            list.agent_counts(&id("lead")),
            Some(Counts {
                agents: 3,
                done: 1,
                working: 1,
                waiting: 0
            })
        );
    }
    /// Active leads list first, under their header, each a card over the
    /// workstreams it started, closed by `--`, then the other active
    /// sessions, which alone the active shelf counts; a settled lead lists
    /// on its shelf. A lead reads its
    /// sessions' results itself: their Done doesn't rank it, though its own
    /// does. A lead is in no project, so a project filter that hides the
    /// others leaves it.
    #[test]
    fn active_leads_list_apart_over_their_families() {
        let lead = |text: &str, title: &str, updated: i64| SavedSession {
            kind: Kind::Lead,
            ..saved(text, Some(title), updated)
        };
        let mut list = SessionList::default();
        list.set_saved(
            &here(),
            vec![
                // Newer than any turn here ends.
                lead("next", "Next", 20),
                saved("other", Some("Other"), 6),
                started("w1", "Write", 5, "lead"),
                lead("lead", "Lead", 3),
                lead("past", "Past", 2),
            ],
        );
        mark(&mut list, "past", SessionMark::Done { at: 10 });
        rebuild(&mut list, 10);
        let listed = [
            "[Leads]",
            "Next",
            "--",
            "Lead",
            "= Write",
            "--",
            "[Sessions]",
            "Other",
            "~",
            "[Settled 1]",
        ];
        assert_eq!(shown(&list), listed);
        assert_eq!(list.count(Shelf::Active), 1);
        let counts = list.family_counts(|_, _, _| Vec::new());
        assert_eq!(
            counts.machines[&here()],
            4,
            "the lead and its workstream count once"
        );

        let writes = job("w1", JobActivity::Working, None);
        list.set_jobs(&here(), vec![writes], Instant::now(), 11);
        rebuild(&mut list, 11);
        let working = ["[Leads]", "Next", "--", "Lead", "= Write", "--"];
        assert_eq!(shown(&list)[..6], working);
        // Write's turn ends off screen, and a session Lead starts asks.
        let asks = JobSession {
            parent: Some(id("lead")),
            ..job("w2", JobActivity::Waiting, None)
        };
        list.set_seen(&here(), ended(&["w1"]));
        list.set_jobs(&here(), vec![asks], Instant::now(), 12);
        rebuild(&mut list, 12);
        let asking = ["[Leads]", "Lead", "= job w2", "= Write", "--", "Next"];
        assert_eq!(shown(&list)[..6], asking);
        list.set_jobs(&here(), Vec::new(), Instant::now(), 13);
        rebuild(&mut list, 13);
        let quiet = ["[Leads]", "Next", "--", "Lead", "= Write", "--"];
        assert_eq!(shown(&list)[..6], quiet);
        // Lead's own turn ends off screen.
        list.set_jobs(
            &here(),
            vec![job("lead", JobActivity::Working, None)],
            Instant::now(),
            14,
        );
        list.set_seen(&here(), ended(&["w1", "lead"]));
        list.set_jobs(&here(), Vec::new(), Instant::now(), 15);
        rebuild(&mut list, 15);
        let ranked = ["[Leads]", "Lead", "= Write", "--", "Next", "--"];
        assert_eq!(shown(&list)[..6], ranked);

        // Kept to a project none of them is in.
        let mut filter = Filter::default();
        filter.toggle_project(&Place::new(here(), "/srv"));
        list.set_filter(filter);
        rebuild(&mut list, 15);
        let kept = ["[Leads]", "Lead", "--", "Next", "--", "~", "[Settled 1]"];
        assert_eq!(shown(&list), kept);
    }

    /// Only matches appear. A started session has its own rank and
    /// selection in results; when hidden, its parent represents it.
    #[test]
    fn search_and_project_filters_list_matching_sessions_individually() {
        let mut list = SessionList::default();
        list.set_saved(
            &here(),
            vec![
                SavedSession {
                    workspace: 1,
                    ..started("w2", "Test the parser", 5, "lead")
                },
                started("w1", "Write the parser", 4, "lead"),
                saved("lead", Some("Plan the release"), 3),
                saved("other", Some("Other work"), 2),
            ],
        );
        let roots = |ix: usize| match ix {
            0 => ("atlas", Path::new("/w")),
            _ => ("srv", Path::new("/srv")),
        };
        let relist = |list: &mut SessionList| {
            list.rebuild(10, &HashSet::new(), super::super::tests::named(roots));
        };
        let counts = list.family_counts(super::super::tests::named(roots));
        assert_eq!(counts.projects[&Place::new(here(), "/w")], 3);
        assert_eq!(counts.machines[&here()], 4);
        list.set_on_screen(Some(&id("w1")));
        list.set_query("write");
        relist(&mut list);
        assert_eq!(shown(&list), ["Write the parser"]);
        assert_eq!(list.count(Shelf::Active), 1);

        list.set_query("plan");
        relist(&mut list);
        assert_eq!(shown(&list), ["Plan the release"]);
        assert!(list.represents_on_screen(list.row(&id("lead")).expect("starter")));

        // Test asks outside the chosen project; the other sessions keep
        // their own ranks.
        list.set_query("");
        let asks = job("w2", JobActivity::Waiting, None);
        list.set_jobs(&here(), vec![asks], Instant::now(), 10);
        let mut filter = Filter::default();
        filter.toggle_project(&Place::new(here(), "/w"));
        list.set_filter(filter.clone());
        relist(&mut list);
        assert_eq!(
            shown(&list),
            ["Write the parser", "Plan the release", "Other work"]
        );
        assert!(list.represents_on_screen(list.row(&id("w1")).expect("shown child")));
        assert!(!list.represents_on_screen(list.row(&id("lead")).expect("starter")));
        filter.toggle_project(&Place::new(here(), "/w"));
        filter.toggle_project(&Place::new(here(), "/srv"));
        list.set_filter(filter);
        relist(&mut list);
        assert_eq!(shown(&list), ["Test the parser"]);
    }

    /// Subagents rank a family and appear in Agents but never list, even
    /// in search. Orphan subagents and their descendants count nowhere.
    /// An old finished run doesn't wake a settled family.
    #[test]
    fn subagents_list_nowhere_but_rank_their_family() {
        let mut list = SessionList::default();
        list.set_saved(
            &here(),
            vec![
                saved("other", Some("Other"), 12),
                saved("lead", Some("Lead"), 10),
                started("w1", "Write", 9, "lead"),
            ],
        );
        let subagents = |list: &mut SessionList| {
            let ran = ["a1", "a2", "a3", "a4"];
            let children = ran.map(|text| (id(text), Child::subagent("explorer")));
            list.set_children(&here(), children.into());
        };
        let subagent = |text: &str, activity, parent: &str| JobSession {
            parent: Some(id(parent)),
            ..job(text, activity, None)
        };
        subagents(&mut list);
        let jobs = vec![
            subagent("a1", JobActivity::Waiting, "lead"),
            subagent("a2", JobActivity::Ended(RunEnd::Done), "lead"),
            subagent("a3", JobActivity::Working, "gone"),
            subagent("a4", JobActivity::Waiting, "a3"),
        ];
        list.set_jobs(&here(), jobs, Instant::now(), 13);
        rebuild(&mut list, 13);
        assert_eq!(shown(&list), ["Lead", "Other"]);
        assert_eq!(
            list.agent_counts(&id("lead")),
            Some(Counts {
                agents: 3,
                waiting: 1,
                ..Counts::default()
            })
        );
        assert_eq!(list.only_request(&id("lead")), Some(&id("a1")));
        let lead = id("lead");
        let mut children: Vec<&str> = list
            .children_of(&lead)
            .map(|row| row.id.id.as_str())
            .collect();
        children.sort_unstable();
        assert_eq!(children, ["a1", "a2", "w1"]);
        let listed: Vec<&str> = list.rows().map(|row| row.id.id.as_str()).collect();
        assert!(
            !listed.iter().any(|id| ["a3", "a4"].contains(id)),
            "{listed:?}"
        );
        list.set_query("job a");
        rebuild(&mut list, 13);
        assert!(shown(&list).is_empty(), "{:?}", shown(&list));

        let mut list = SessionList::default();
        subagents(&mut list);
        list.set_saved(&here(), vec![saved("lead", Some("Lead"), 10)]);
        mark(&mut list, "lead", SessionMark::Done { at: 20 });
        let kept = subagent("a2", JobActivity::Ended(RunEnd::Done), "lead");
        list.set_jobs(&here(), vec![kept], Instant::now(), 30);
        rebuild(&mut list, 30);
        assert_eq!(
            list.row(&id("lead")).map(|row| row.shelf),
            Some(Shelf::Settled)
        );
    }
}
