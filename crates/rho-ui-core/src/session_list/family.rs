//! The top-most listed starter represents its family. A lead tops its own,
//! whoever started it ([`Row::folds_under`]). Family activity sets
//! its shelf and rank; the inline summary counts all its descendants, as in
//! Agents. A delegated subagent never gets its own sidebar row. A subagent
//! whose parent is missing counts nowhere.

use std::collections::{BTreeSet, HashMap, HashSet};

use crate::{Kind, PromptedBy, SessionKey};

use super::{
    shelf::{self, Shelf},
    Activity, Attention, Ended, Item, Row, SessionList, Status,
};

/// Sort keys for a session, alone or representing its family.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Rank {
    pub(super) updated: Option<i64>,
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
    pub(super) rank: Rank,
    /// Any session of it is busy, which keeps it active.
    pub busy: bool,
    /// A session under the starter works, waits or watches a pull request,
    /// and may yet wake the starter with what comes of it.
    under_way: bool,
    /// Where it is when none of it is busy: by its starter's mark and its
    /// newest activity, or for an MCP holder by its sessions' shelves.
    pub(super) rest: Shelf,
    /// The starter has a saved session to move, its own or a holder's child.
    movable: bool,
}

impl FamilyMarks {
    /// Whether the family is Done, as its section's header counts it: a
    /// lead by its own turn, a session by its family's.
    pub(super) fn done(&self) -> bool {
        self.attention() == Attention::Done
    }

    /// What the family wants of the person.
    pub(super) fn attention(&self) -> Attention {
        self.rank.attention
    }
}

/// Whom the end of a row's last turn is news to ([`Row::audience`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Audience {
    /// The user, who waits on it or on the work it ends.
    Person,
    /// The user, once the sessions under it are at rest: until then they
    /// may wake it again.
    PersonLater,
    /// The session that started it, which reads the result itself.
    Starter,
}

/// What the agents represented by a session are doing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    /// Every child that shows.
    pub agents: usize,
    /// Those that wait for the user.
    pub waiting: usize,
    /// Those whose turn failed since a person last saw them.
    pub failed: usize,
    /// Those that work.
    pub working: usize,
    /// Those that work, wait on background work, watch a pull request, ask
    /// their starter or are queued.
    pub in_progress: usize,
}

#[derive(Debug, Default)]
pub(super) struct Agents {
    /// How many wait for the user.
    waiting: usize,
    only_request: Option<SessionKey>,
    /// See [`Row::failed_for_user`].
    pub(super) failed_for_user: usize,
    indirect: HashSet<SessionKey>,
}

impl Counts {
    fn add(&mut self, row: &Row) {
        self.agents += 1;
        // One marked Done may still watch a pull request.
        self.in_progress += usize::from(row.in_progress() && !row.finished());
        match row.attention() {
            Attention::Asks => self.waiting += 1,
            Attention::Failed if !row.away() => self.failed += 1,
            Attention::Runs
                if matches!(
                    row.activity,
                    Activity::Working(_) | Activity::Asking | Activity::Queued(_)
                ) =>
            {
                self.working += 1;
            }
            Attention::Failed | Attention::Done | Attention::Rests | Attention::Runs => {}
        }
    }
}

impl Agents {
    fn add(&mut self, row: &Row) {
        self.failed_for_user += usize::from(row.failed_for_user());
        if row.attention() == Attention::Asks {
            self.waiting += 1;
            self.only_request = (self.waiting == 1).then(|| row.id.clone());
        }
    }
}

/// Whether a header shows what it heads.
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
        if session.shelf < self.shelf {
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

    /// Whom the end of its last turn is news to, as of the last rebuild:
    /// the user, for a turn a person is behind, in whatever session, and
    /// for a main session's, once no session under it is under way or if
    /// it failed, as it then waits on the user. From a daemon that doesn't
    /// say who is behind a turn, or names a kind this core doesn't know,
    /// every turn of a main session is the user's, and none under one.
    pub fn audience(&self) -> Audience {
        match (self.last_turn.prompted_by, self.family) {
            (_, Family::Hidden) => Audience::Starter,
            (Some(PromptedBy::Person), _) => Audience::Person,
            (_, Family::Started { .. }) => Audience::Starter,
            (Some(PromptedBy::Agent | PromptedBy::Rho), Family::Top(marks))
                if marks.under_way && !self.last_turn.failed =>
            {
                Audience::PersonLater
            }
            (_, Family::Top(_)) => Audience::Person,
        }
    }

    /// Whether it counts, and but for a subagent shows in the list: all
    /// but a subagent whose parent the list doesn't hold.
    pub fn listed(&self) -> bool {
        self.family != Family::Hidden
    }

    /// Whether it stands under the session that started it, which reads its
    /// results.
    pub fn is_started(&self) -> bool {
        matches!(self.family, Family::Started { .. })
    }

    /// Whether its last turn failed on a prompt of the user, who hasn't seen
    /// it. No agent handles that: rho tells a starter only of the turns it
    /// prompted itself.
    pub(super) fn failed_for_user(&self) -> bool {
        self.ended == (Ended::Failed { unseen: true })
            && self.activity.is_idle()
            && !self.away()
            && self.audience() == Audience::Person
    }

    /// What a lead's tree counts of a session. A lead reads its sessions'
    /// results itself, so one of those that is Done or failed rests there.
    /// Its own row still says so. What ranks a lead is narrower: see
    /// [`Families::marks`].
    pub(super) fn attention_under(&self, starter: Kind) -> Attention {
        match (starter, self.attention()) {
            (Kind::Lead, Attention::Failed | Attention::Done) => Attention::Rests,
            (_, attention) => attention,
        }
    }
}

/// Session families as of one rebuild. Holders are not sessions, so each
/// session of theirs is the root of its own family.
pub(super) struct Families {
    /// The row each folds under, if the list holds it.
    pub(super) parents: Vec<Option<usize>>,
    starters: Vec<Option<usize>>,
    members: HashMap<usize, Vec<usize>>,
}

impl Families {
    /// Works out who folds under whom among `rows`.
    pub(super) fn of(rows: &[Row]) -> Self {
        let links: Vec<_> = rows
            .iter()
            .map(|row| (&row.id, row.folds_under()))
            .collect();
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
            .fold(starter.updated, Ord::max);
        let busy = !starter.activity.is_idle() || members().any(|row| !row.activity.is_idle());
        let rest = shelf::shelf(starter.mark, updated, now);
        let mut pressing = members()
            .filter(|row| row.apart_from(rest, now).is_none())
            .map(Row::attention);
        let under_way = members().any(|row| {
            !row.activity.is_idle() || (row.watching && row.apart_from(rest, now).is_none())
        });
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
            under_way,
            rest,
            movable: starter.saved,
        }
    }
}

impl SessionList {
    /// The main session of session `id`, listed directly in the sidebar:
    /// the top-most listed one of its family, itself for a lead. `None` if
    /// the list doesn't hold `id` or hides it ([`Family::Hidden`]).
    pub fn main_session(&self, id: &SessionKey) -> Option<&Row> {
        let ix = self.rows.iter().position(|row| row.id == *id)?;
        let top = Families::of(&self.rows).starter(ix);
        Some(&self.rows[top.unwrap_or(ix)]).filter(|row| row.listed())
    }

    /// The lead session `id` is under, where a search lists `id` in the
    /// active shelf without that lead, as of the last rebuild.
    pub fn lead_left_out(&self, id: &SessionKey) -> Option<&Row> {
        self.left_out.get(id).map(|&ix| &self.rows[ix])
    }

    /// The main sessions ([`Self::main_session`]) of the sessions `picks`
    /// picks, each once.
    pub fn main_sessions_of(&self, picks: impl Fn(&Row) -> bool) -> Vec<&Row> {
        let families = Families::of(&self.rows);
        let tops: BTreeSet<usize> = (self.rows.iter().enumerate())
            .filter(|(_, row)| row.listed() && picks(row))
            .map(|(ix, _)| families.starter(ix).unwrap_or(ix))
            .collect();
        tops.into_iter().map(|ix| &self.rows[ix]).collect()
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
        self.under.clear();
        self.representative = None;
        self.count_under(families);
        for (ix, row) in self.rows.iter().enumerate().filter(|(_, row)| row.listed()) {
            if families.parents[ix].is_some() {
                if self.is_on_screen(ix) {
                    let shown = |index| {
                        self.items.iter().any(|item| {
                            matches!(*item, Item::Session(i) | Item::Shelved(i) | Item::Lead(i) if i == index)
                        })
                    };
                    self.representative = families
                        .starter(ix)
                        .filter(|&top| shown(top) && !shown(ix))
                        .map(|top| self.rows[top].id.clone());
                }
            } else if let Some(holder) = row.parent_id().and_then(|id| self.holders.get_mut(id)) {
                holder.include(row);
            }
        }
    }

    /// Counts what all the sessions under each do, those they started in turn
    /// too, once: an Agents tab asks for many rows' at every draw.
    fn count_under(&mut self, families: &Families) {
        for (ix, row) in self.rows.iter().enumerate() {
            // One without a top starter is a top itself or in a loop.
            let Some(top) = families.starter(ix).filter(|_| row.listed()) else {
                continue;
            };
            let parent = families.parents[ix];
            let mut next = parent;
            while let Some(up) = next {
                let starter = &self.rows[up];
                self.under.entry(starter.id.clone()).or_default().add(row);
                if starter.kind == Kind::Session {
                    let agents = self.agents.entry(starter.id.clone()).or_default();
                    agents.add(row);
                    if up == top && parent != Some(top) {
                        agents.indirect.insert(row.id.clone());
                    }
                }
                next = families.parents[up];
            }
        }
    }

    /// A top ordinary session represents all descendants in Agents, so a
    /// request under a hidden child stays reachable. Other sessions list
    /// their direct children; leads have their own tree.
    pub fn agents_of<'a>(&'a self, id: &'a SessionKey) -> impl Iterator<Item = &'a Row> + 'a {
        let agents = self.agents.get(id);
        self.rows().filter(move |row| {
            row.folds_under() == Some(id)
                || agents.is_some_and(|group| group.indirect.contains(&row.id))
        })
    }

    /// What all the sessions under `id` do, however deep, as of the last
    /// rebuild. None for leads and sessions without children.
    pub fn agent_counts(&self, id: &SessionKey) -> Option<Counts> {
        let counts = self.under.get(id)?;
        self.agents.contains_key(id).then_some(*counts)
    }

    /// What `row` says in an Agents tab of the sessions under it, however
    /// deep, if anything: that some need the user, and where it has no
    /// `status` of its own to say, that some failed or are in progress.
    pub(super) fn counts_shown(&self, row: &Row, status: Option<Status>) -> Option<Counts> {
        let counts = *self.under.get(&row.id)?;
        let presses = counts.failed + counts.in_progress > 0;
        (counts.waiting > 0 || (status.is_none() && presses)).then_some(counts)
    }

    /// The only session under `id` that needs the user, if exactly one does.
    pub fn only_request(&self, id: &SessionKey) -> Option<SessionKey> {
        match self.lead_ix(id) {
            Some(ix) => self.lead_summary(ix, |_| None).only_request,
            None => self.agents.get(id)?.only_request.clone(),
        }
    }

    /// Whether this row is on screen or represents a child without a row.
    pub fn represents_on_screen(&self, row: &Row) -> bool {
        self.on_screen() == Some(&row.id) || self.representative.as_ref() == Some(&row.id)
    }

    /// Whether a session represents the sessions it started, as without a
    /// search and filter.
    pub(super) fn is_grouped(&self) -> bool {
        self.query.is_empty() && self.filter.is_empty()
    }

    /// A search or filter lists each match with its own rank. Active
    /// leads always rank by what the whole family needs from the person.
    pub(super) fn rank(&self, row: &Row) -> Option<Rank> {
        if !row.lists_by_itself() {
            return None;
        }
        let grouped = self.is_grouped();
        // It works in no project to filter by, and its bot always shows.
        if row.is_channels() && self.query.is_empty() {
            return None;
        }
        match row.family {
            Family::Hidden => None,
            Family::Started { .. } if grouped => None,
            Family::Top(marks)
                if grouped || row.kind == Kind::Lead && row.shelf == Shelf::Active =>
            {
                Some(marks.rank)
            }
            Family::Top(_) | Family::Started { .. } => Some(Rank {
                attention: row.attention(),
                updated: row.updated,
            }),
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
            // Short, and mostly empty: a set would hash for every row.
            let mut seen = Vec::new();
            let mut top = None;
            let mut next = parents[ix];
            while let Some(up) = next {
                if up == ix || seen.contains(&up) {
                    return None;
                }
                seen.push(up);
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

    use crate::TurnInstant;

    use super::*;
    use crate::{
        session_list::{
            tests::{ended, here, id, job, mark, rebuild, rebuild_watching, saved, shown},
            Filter, JobSession, Part, SavedSession, Section,
        },
        Child, JobActivity, LastTurn, MachineId, Place, RunEnd, SessionMark,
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
        list.set_jobs(&here(), vec![running], TurnInstant::now(), 5);
        rebuild(&mut list, 5);
        assert_eq!(list.family(&id("lead")), [id("lead"), id("w1")]);
        assert!(list.pinned_with(&id("lead")).is_empty(), "active");

        // Snoozed as it was moved, the family's Restore, or its pin, leaves
        // Merge out.
        list.set_jobs(&here(), Vec::new(), TurnInstant::now(), 6);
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
                started("tip", "Lint", 6, "leaf"),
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

        // Each above it represents the one that's waiting, however deep.
        let root = id("lead");
        let waiting = |text| job(text, JobActivity::Waiting, None);
        list.set_jobs(&here(), vec![waiting("tip")], TurnInstant::now(), 6);
        rebuild(&mut list, 6);
        assert_eq!(list.only_request(&root), Some(id("tip")));
        assert_eq!(list.only_request(&id("w1")), Some(id("tip")));
        list.set_jobs(
            &here(),
            vec![waiting("leaf"), waiting("w2")],
            TurnInstant::now(),
            7,
        );
        rebuild(&mut list, 7);
        assert_eq!(list.only_request(&root), None);
        assert_eq!(
            list.agent_counts(&root),
            Some(Counts {
                agents: 4,
                waiting: 2,
                ..Counts::default()
            })
        );
        let agents: Vec<_> = list
            .agents_of(&root)
            .map(|row| row.id.id.as_str())
            .collect();
        assert_eq!(agents, ["tip", "leaf", "w2", "w1"]);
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
        list.toggle(Part::Settled);
        rebuild(&mut list, 10);
        // Newer than Solo by its newest session, though Lead itself isn't.
        assert_eq!(shown(&list)[3..], ["Lead", "Solo"]);

        let asks = JobSession {
            parent: Some(id("lead")),
            ..job("w3", JobActivity::Waiting, None)
        };
        let writes = job("w1", JobActivity::Working, None);
        list.set_jobs(&here(), vec![asks, writes], TurnInstant::now(), 11);
        rebuild(&mut list, 11);
        assert_eq!(shown(&list), ["Lead", "Other", "~", "[Settled 1]", "Solo"]);
        assert_eq!(
            list.agent_counts(&id("lead")),
            Some(Counts {
                agents: 3,
                waiting: 1,
                working: 1,
                in_progress: 1,
                ..Counts::default()
            })
        );
        assert_eq!(list.only_request(&id("lead")), Some(id("w3")));

        // Write's turn ends off screen while Test works: the line counts
        // both, and Done ranks the family over Other at rest.
        let testing = || job("w2", JobActivity::Working, None);
        list.set_last_turns(&here(), ended(&["w1"]));
        list.set_jobs(&here(), vec![testing()], TurnInstant::now(), 12);
        rebuild(&mut list, 12);
        assert_eq!(shown(&list)[..2], ["Lead", "Other"]);
        assert_eq!(
            list.agent_counts(&id("lead")),
            Some(Counts {
                agents: 3,
                working: 1,
                in_progress: 1,
                ..Counts::default()
            })
        );
        assert_eq!(list.only_request(&id("lead")), None);

        let ask = |text: &str| JobSession {
            parent: Some(id("lead")),
            ..job(text, JobActivity::Waiting, None)
        };
        list.set_jobs(&here(), vec![ask("w1"), ask("w2")], TurnInstant::now(), 13);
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
        list.set_jobs(&here(), vec![testing()], TurnInstant::now(), 60);
        list.set_last_turns(&here(), ended(&["w2"]));
        list.set_jobs(&here(), Vec::new(), TurnInstant::now(), 60);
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

        list.set_query("w2");
        rebuild(&mut list, 100);
        assert_eq!(shown(&list), ["job w2"]);
        list.set_query("");
        rebuild(&mut list, 200);
        assert_eq!(list.family(&id("lead")), [id("lead"), id("w3"), id("w1")]);
        list.set_jobs(&here(), vec![testing()], TurnInstant::now(), 210);
        list.set_jobs(&here(), Vec::new(), TurnInstant::now(), 211);
        rebuild(&mut list, 211);
        assert_eq!(shown(&list), ["Lead", "Other"]);

        // Test merges again, and Lead settles.
        mark(&mut list, "w2", SessionMark::Done { at: 300 });
        mark(&mut list, "lead", SessionMark::Done { at: 300 });
        list.toggle(Part::Settled);
        rebuild(&mut list, 300);
        assert_eq!(shown(&list)[2..], ["[Settled 1]", "Lead"]);
        list.set_query("w2");
        rebuild(&mut list, 300);
        assert_eq!(shown(&list), ["[Settled 1]", "job w2"]);
        list.set_query("");

        // Snoozed together, then woken by Write's turn.
        for snoozed in ["lead", "w1", "w2", "w3"] {
            mark(&mut list, snoozed, SessionMark::Snoozed { until: 1000 });
        }
        let writes = job("w1", JobActivity::Working, None);
        list.set_jobs(&here(), vec![writes], TurnInstant::now(), 310);
        rebuild(&mut list, 310);
        assert_eq!(shown(&list), ["Lead", "Other"]);
        assert_eq!(
            list.agent_counts(&id("lead")),
            Some(Counts {
                agents: 3,
                working: 1,
                in_progress: 1,
                ..Counts::default()
            })
        );
    }
    /// Active leads rank separately, above the other active sessions,
    /// which alone the active shelf counts; a settled lead lists on its
    /// shelf. A lead reads its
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
            "Lead",
            "[Sessions]",
            "Other",
            "~",
            "[Settled 1]",
        ];
        assert_eq!(shown(&list), listed);
        assert_eq!(list.count(Part::Active), 1);
        let counts = list.family_counts(|_, _, _| Vec::new());
        assert_eq!(counts.machines[&here()], 5, "filters list each match");

        let writes = job("w1", JobActivity::Working, None);
        list.set_jobs(&here(), vec![writes], TurnInstant::now(), 11);
        rebuild(&mut list, 11);
        assert_eq!(shown(&list), listed);
        // Write's turn ends off screen, and a session Lead starts asks.
        let asks = JobSession {
            parent: Some(id("lead")),
            ..job("w2", JobActivity::Waiting, None)
        };
        list.set_last_turns(&here(), ended(&["w1"]));
        list.set_jobs(&here(), vec![asks], TurnInstant::now(), 12);
        rebuild(&mut list, 12);
        assert_eq!(shown(&list)[..3], ["[Leads]", "Lead", "Next"]);
        list.set_jobs(&here(), Vec::new(), TurnInstant::now(), 13);
        rebuild(&mut list, 13);
        assert_eq!(shown(&list), listed);
        // Lead's own turn ends off screen.
        list.set_jobs(
            &here(),
            vec![job("lead", JobActivity::Working, None)],
            TurnInstant::now(),
            14,
        );
        list.set_last_turns(&here(), ended(&["w1", "lead"]));
        list.set_jobs(&here(), Vec::new(), TurnInstant::now(), 15);
        rebuild(&mut list, 15);
        assert_eq!(shown(&list)[..3], ["[Leads]", "job lead", "Next"]);

        // Kept to a project none of them is in.
        let mut filter = Filter::default();
        filter.toggle_project(&Place::new(here(), "/srv"));
        list.set_filter(filter);
        rebuild(&mut list, 15);
        let kept = ["[Leads]", "job lead", "Next", "~", "[Settled 1]"];
        assert_eq!(shown(&list), kept);
    }

    /// A lead another session started heads a family of its own, from the
    /// first word of its job on. Neither its starter's counts nor its
    /// moves take it in, nor its own the starter, and the folded headers
    /// count each family once. A subagent stays its parent's whatever agent
    /// it runs.
    #[test]
    fn a_lead_heads_its_own_family_whoever_started_it() {
        let lead = |session: SavedSession| SavedSession {
            kind: Kind::Lead,
            agent: Some("lead".to_owned()),
            ..session
        };
        let mut list = SessionList::default();
        list.set_saved(
            &here(),
            vec![
                started("w1", "Write", 9, "first"),
                lead(saved("first", Some("First"), 8)),
                saved("plain", Some("Plain"), 7),
            ],
        );
        // The daemon's jobs come before the list that has the new sessions.
        let waits = |text: &str, parent: &str| JobSession {
            parent: Some(id(parent)),
            ..job(text, JobActivity::Waiting, None)
        };
        let children = HashMap::from([
            (id("second"), Child::started(Some("lead"))),
            (id("w2"), Child::started(None)),
            (id("third"), Child::started(Some("lead"))),
            (id("sub"), Child::subagent("lead")),
        ]);
        list.set_children(&here(), children);
        let jobs = vec![
            waits("second", "first"),
            waits("w2", "second"),
            waits("third", "plain"),
            waits("sub", "plain"),
        ];
        list.set_jobs(&here(), jobs, TurnInstant::now(), 10);
        rebuild(&mut list, 10);
        let mut leads: Vec<&str> = list.leads().map(|row| row.id.id.as_str()).collect();
        leads.sort_unstable();
        assert_eq!(leads, ["first", "second", "third"]);
        let main = |text: &str| list.main_session(&id(text)).map(|row| row.id.clone());
        for (session, top) in [("w1", "first"), ("w2", "second"), ("sub", "plain")] {
            assert_eq!(main(session), Some(id(top)), "{session}");
        }
        assert_eq!(list.only_request(&id("plain")), Some(id("sub")));
        let asks = |text: &str| list.lead_tree(&id(text)).expect("a lead").asks.len();
        let row = list.row(&id("first")).expect("listed");
        let asking = |row: &Row| row.attention() == Attention::Asks;
        assert!(!asking(row));
        assert!(list
            .main_sessions_of(asking)
            .iter()
            .all(|main| main.id != id("first")));
        assert_eq!(asks("first"), 0);
        let children = |text: &str| -> Vec<SessionKey> {
            let parent = id(text);
            let rows = list.children_of(&parent);
            rows.map(|row| row.id.clone()).collect()
        };
        assert_eq!(children("first"), [id("w1")]);
        assert_eq!(children("second"), [id("w2")]);

        // Folded, each family counts once, under one header.
        for section in Section::ALL {
            list.toggle_section(section);
        }
        rebuild(&mut list, 10);
        let folded = [
            "[Leads › 3, 2 waiting, 0 done]",
            "[Sessions › 1, 1 waiting, 0 done]",
        ];
        assert_eq!(shown(&list), folded);
        for section in Section::ALL {
            list.toggle_section(section);
        }

        list.set_jobs(&here(), Vec::new(), TurnInstant::now(), 11);
        list.set_saved(
            &here(),
            vec![
                started("w2", "Test", 9, "second"),
                lead(started("second", "Second", 9, "first")),
                started("w1", "Write", 9, "first"),
                lead(saved("first", Some("First"), 8)),
            ],
        );
        assert_eq!(list.family(&id("first")), [id("first"), id("w1")]);
        assert_eq!(list.family(&id("second")), [id("second"), id("w2")]);
        mark(&mut list, "first", SessionMark::Done { at: 12 });
        rebuild(&mut list, 12);
        let after = ["[Leads]", "job third", "Second", "~", "[Settled 1]"];
        assert_eq!(shown(&list), after, "the list may be older than its end");
    }

    /// A match under a lead the search leaves out says which, even under a
    /// listed orchestrator, as matches aren't nested. One whose lead the
    /// search lists, or whose starter is no lead, doesn't, nor any without
    /// a search.
    #[test]
    fn a_match_says_which_lead_the_search_leaves_out() {
        let mut list = SessionList::default();
        list.set_saved(
            &here(),
            vec![
                started("worker", "Write the parser", 5, "orch"),
                started("orch", "Plan the parser", 4, "lead"),
                SavedSession {
                    kind: Kind::Lead,
                    ..saved("lead", Some("Ship the release"), 3)
                },
                started("child", "Test the parser", 2, "plain"),
                saved("plain", Some("Other work"), 1),
            ],
        );
        for (query, says) in [
            ("parser", &[("worker", "lead"), ("orch", "lead")][..]),
            ("write", &[("worker", "lead")]),
            ("the", &[]),
            ("", &[]),
        ] {
            list.set_query(query);
            rebuild(&mut list, 10);
            let named: Vec<_> = ["worker", "orch", "lead", "child", "plain"]
                .into_iter()
                .filter_map(|text| Some((text, list.lead_left_out(&id(text))?.id.clone())))
                .collect();
            let says: Vec<_> = says.iter().map(|&(text, lead)| (text, id(lead))).collect();
            assert_eq!(named, says, "searching {query:?}");
        }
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
            list.rebuild(
                10,
                TurnInstant::now(),
                &HashSet::new(),
                super::super::tests::named(roots),
            );
        };
        let counts = list.family_counts(super::super::tests::named(roots));
        assert_eq!(counts.projects[&Place::new(here(), "/w")], 3);
        assert_eq!(counts.machines[&here()], 4);
        list.set_on_screen(Some(&id("w1")));
        list.set_query("write");
        relist(&mut list);
        assert_eq!(shown(&list), ["Write the parser"]);
        assert_eq!(list.count(Part::Active), 1);

        list.set_query("plan");
        relist(&mut list);
        assert_eq!(shown(&list), ["Plan the release"]);
        assert!(list.represents_on_screen(list.row(&id("lead")).expect("starter")));

        // Test asks outside the chosen project; the other sessions keep
        // their own ranks.
        list.set_query("");
        let asks = job("w2", JobActivity::Waiting, None);
        list.set_jobs(&here(), vec![asks], TurnInstant::now(), 10);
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
        assert_eq!(shown(&list), ["job w2"]);
    }

    /// Whom a turn's end is news to: a person's turn to the user, in a child
    /// too; a lead's that a report woke once nothing under it is under way,
    /// or it failed; and from a daemon that doesn't say who is behind it, a
    /// main session's alone.
    #[test]
    fn a_turns_end_is_news_to_who_waits_on_it() {
        use Audience::{Person, PersonLater, Starter};
        use JobActivity::{Queued, Working};
        use PromptedBy as By;
        let failed = LastTurn {
            failed: true,
            ..LastTurn::default()
        };
        // Who is behind the turn, what the lead's one worker does, whether
        // it watches a pull request, and whom the end of that turn is news
        // to: the lead's, and the worker's.
        let cases = [
            (None, Some(Working), false, Person, Starter),
            (Some(By::Unknown), Some(Working), false, Person, Starter),
            (Some(By::Person), Some(Working), true, Person, Person),
            (Some(By::Agent), Some(Working), false, PersonLater, Starter),
            (
                Some(By::Agent),
                Some(Queued(None)),
                false,
                PersonLater,
                Starter,
            ),
            (Some(By::Agent), None, true, PersonLater, Starter),
            (Some(By::Rho), Some(Working), false, PersonLater, Starter),
            (Some(By::Agent), None, false, Person, Starter),
        ];
        for (prompted_by, does, watches, lead, worker) in cases {
            let says = format!("{prompted_by:?}'s, {does:?}, watching: {watches}");
            let turn = LastTurn {
                prompted_by,
                ..LastTurn::default()
            };
            let mut list = SessionList::default();
            list.set_saved(
                &here(),
                vec![saved("lead", None, 2), started("w1", "Write", 1, "lead")],
            );
            list.set_last_turns(&here(), [(id("lead"), turn), (id("w1"), turn)].into());
            let jobs = does.map(|does| job("w1", does, None));
            list.set_jobs(&here(), jobs.into_iter().collect(), TurnInstant::now(), 3);
            let watching: &[&str] = if watches { &["w1"] } else { &[] };
            rebuild_watching(&mut list, 3, watching);
            let audience = |list: &SessionList, text| list.row(&id(text)).map(Row::audience);
            assert_eq!(audience(&list, "lead"), Some(lead), "the lead: {says}");
            assert_eq!(audience(&list, "w1"), Some(worker), "the worker: {says}");

            let turns = [(
                id("lead"),
                LastTurn {
                    prompted_by,
                    ..failed
                },
            )];
            list.set_last_turns(&here(), turns.into());
            rebuild_watching(&mut list, 3, watching);
            assert_eq!(audience(&list, "lead"), Some(Person), "failed: {says}");
        }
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
        list.set_jobs(&here(), jobs, TurnInstant::now(), 13);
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
        assert_eq!(list.only_request(&id("lead")), Some(id("a1")));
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
        list.set_jobs(&here(), vec![kept], TurnInstant::now(), 30);
        rebuild(&mut list, 30);
        assert_eq!(
            list.row(&id("lead")).map(|row| row.shelf),
            Some(Shelf::Settled)
        );
    }
}
