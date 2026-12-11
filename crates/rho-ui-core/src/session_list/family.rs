//! A session's children fold under it: the sessions it started through
//! session control, as rho's `sessions` tool does, one level deep, under
//! the top-most session up the parents that the list holds. The subagents
//! its `agent` tool runs are its own, which its Agents tab lists: the
//! sidebar draws none and its fold line counts none, but they keep its
//! family busy and rank it, so one that asks the user lifts its family; a
//! subagent whose parent the list doesn't hold counts nowhere.
//! [`Families`] works out which row each folds under and what each family
//! comes to ([`FamilyMarks`]), which shelves, ranks and dates it, and
//! [`SessionList::push_family`] lays one out under its starter. An active
//! family's fold leaves out the sessions of it that are settled or snoozed
//! on their own ([`Row::away`]): a line at its end ([`SettledLine`]) holds
//! them, held open while one of them is on screen.

use std::collections::{HashMap, HashSet};

use crate::{Kind, SessionKey};

use super::{
    shelf::{self, Shelf},
    Activity, Attention, Item, Passes, Row, SessionList,
};

/// The line that holds the sessions of an active family away from its
/// fold ([`Row::away`]), and whether they show under it: at the end of the
/// open fold, or alone under the starter when the fold draws none.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SettledLine {
    /// The starter's index into the rows.
    pub starter: usize,
    /// How many it holds.
    pub count: usize,
    /// Whether they show under it: held open while one of them is on
    /// screen, so a session settled there moves under it in view.
    pub fold: Fold,
}

/// Where a row sits in the list, as of the last rebuild.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Family {
    /// On its own, over the sessions it started if any, with what the
    /// family comes to.
    Top(FamilyMarks),
    /// Folded under the top-most session up its parents that the list
    /// holds, whose family rests on shelf `rest` (`FamilyMarks::rest`).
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
    /// The last activity it ranks by on its shelf, in Unix seconds: the
    /// newest in it, but a lead's own.
    pub(super) updated: i64,
    /// What presses most in it, which ranks it on the active shelf; a
    /// lead's as [`Families::marks`] says.
    pub(super) attention: Attention,
    /// Any session of it is busy, which keeps it active.
    pub busy: bool,
    /// Where it is when none of it is busy: by its starter's mark and its
    /// newest activity, or for an MCP holder by its sessions' shelves.
    pub(super) rest: Shelf,
    /// The starter has a saved session to move, its own or a holder's child.
    movable: bool,
}

/// What a fold line counts of the children that show under a starter:
/// every one, then how many wait for the user, are Done and work. A lead's
/// are never Done here: see `Row::attention_under`.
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

impl Counts {
    /// What `rows`, the children that show under a starter of kind
    /// `starter`, come to.
    fn of<'a>(rows: impl Iterator<Item = &'a Row>, starter: Kind) -> Self {
        let mut counts = Self::default();
        for row in rows {
            counts.agents += 1;
            match row.attention_under(starter) {
                Attention::Asks => counts.waiting += 1,
                Attention::Done => counts.done += 1,
                // One that waits for a slot, or asks its starter, works as
                // soon as it can, as the rail counts it.
                Attention::Runs
                    if matches!(
                        row.activity,
                        Activity::Working(_) | Activity::Asking | Activity::Queued(_)
                    ) =>
                {
                    counts.working += 1;
                }
                Attention::Rests | Attention::Runs => {}
            }
        }
        counts
    }
}

/// Whether a folding line, a family's fold, settled or done line or the
/// Leads header, shows what it heads. Each line's own field says what
/// holds it open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fold {
    /// The user opened it.
    Open,
    /// The user hasn't opened it, or closed it again.
    Closed,
    /// Held open: the user can't close it.
    Showing,
}

/// The session on screen, as the sidebar last said: its row shows under
/// its starter, under the settled line when it is away from the fold
/// ([`Row::away`]).
#[derive(Debug)]
pub(super) struct OnScreen {
    pub(super) id: SessionKey,
    /// Whether a rebuild has opened the fold it is under: once, so the user
    /// can close it again.
    revealed: bool,
}

/// The line under a starter's row: what its children that show come to,
/// and whether they show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FoldLine {
    /// The starter's index into the rows.
    pub starter: usize,
    /// What they come to.
    pub counts: Counts,
    /// Whether they show: held open by the search or the filter, as when
    /// they show some of a starter's sessions and not the starter, which
    /// shows only for them.
    pub fold: Fold,
}

impl Row {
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

    /// Whether it is settled or snoozed apart from its family (`Row::apart`)
    /// while the family shows on the active list: its starter's fold leaves
    /// it out, but for a search, and nothing counts it as wanting the user.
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

    /// What it counts as under a starter of kind `starter`, on its fold
    /// line and in a lead's card: its own, but a lead reads its sessions'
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

/// Which rows fold under which, as of one rebuild.
pub(super) struct Families {
    /// For each row, the row it folds under; see [`starters`].
    starters: Vec<Option<usize>>,
    /// The rows that fold under each starter, newest first.
    members: HashMap<usize, Vec<usize>>,
}

impl Families {
    /// Works out who started whom among `rows`.
    pub(super) fn of(rows: &[Row]) -> Self {
        let parents: Vec<_> = rows.iter().map(|row| (&row.id, row.parent_id())).collect();
        let starters = starters(&parents);
        let mut members: HashMap<usize, Vec<usize>> = HashMap::new();
        for (ix, starter) in starters.iter().enumerate() {
            if let Some(starter) = *starter {
                members.entry(starter).or_default().push(ix);
            }
        }
        Self { starters, members }
    }

    /// The row that row `ix` folds under, if any.
    pub(super) fn starter(&self, ix: usize) -> Option<usize> {
        self.starters[ix]
    }

    /// The rows that fold under row `ix`, newest first: none unless it
    /// started some.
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
        let (rest, movable) = match &starter.holder {
            None => (shelf::shelf(starter.mark, updated, now), starter.saved),
            // Work keeps the other settled sessions under the settled line,
            // even before the working session's date changes.
            Some(_) if busy => (Shelf::Active, false),
            Some(_) => holder_shelf(members().filter(|row| !row.is_delegated()), now),
        };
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
            updated: ranked,
            attention,
            busy,
            rest,
            movable,
        }
    }
}

/// A holder follows its least shelved session: active before snoozed
/// before settled. Only a saved session on that shelf gives it a move.
fn holder_shelf<'a>(sessions: impl Iterator<Item = &'a Row>, now: i64) -> (Shelf, bool) {
    sessions
        .map(|row| (shelf::shelf(row.mark, row.updated, now), row.saved))
        .min_by_key(|&(shelf, saved)| {
            let rank = match shelf {
                Shelf::Active => 0,
                Shelf::Snoozed => 1,
                Shelf::Settled => 2,
            };
            (rank, !saved)
        })
        .unwrap_or((Shelf::Active, false))
}

impl SessionList {
    /// Opens the fold of `starter`, a session that started others, or
    /// closes it. Open folds last this run.
    pub fn toggle_fold(&mut self, starter: &SessionKey) {
        if !self.open_folds.remove(starter) {
            self.open_folds.insert(starter.clone());
        }
    }

    /// Opens or closes the settled line ([`SettledLine`]) of `starter`'s
    /// fold, or of a lead's card its done line ([`super::DoneLine`]). It
    /// stays as left this run, as the fold does.
    pub fn toggle_settled(&mut self, starter: &SessionKey) {
        if !self.open_settled.remove(starter) {
            self.open_settled.insert(starter.clone());
        }
    }

    /// Puts session `id` on screen, or none. The fold it is under opens at
    /// the first rebuild that lists it under its starter, which may come a
    /// poll later, and the user can close it again. While it is on screen
    /// and away ([`Row::away`]), as when it was opened from its starter's
    /// Agents or settled there, the settled line is held open over it.
    pub fn set_on_screen(&mut self, id: Option<&SessionKey>) {
        self.on_screen = id.map(|id| OnScreen {
            id: id.clone(),
            revealed: false,
        });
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
        let families = Families::of(&self.rows);
        let top = self.rows.iter().position(|row| row.id == *starter);
        let Some(top) = top else { return Vec::new() };
        let holder = self.rows[top].holder.is_some();
        let members = families.members(top);
        members
            .iter()
            .map(|&ix| &self.rows[ix])
            .filter(|row| row.saved && row.apart.is_none() && !(holder && row.is_delegated()))
            .map(|row| row.id.clone())
            .collect()
    }

    /// The session on screen, as [`Self::set_on_screen`] last said.
    pub fn on_screen(&self) -> Option<&SessionKey> {
        self.on_screen.as_ref().map(|shown| &shown.id)
    }

    /// Readies the folds for a rebuild: forgets those of sessions the list
    /// no longer holds on their own, and opens the one the session on
    /// screen is under, once it is under one. A starter keeps its fold
    /// while none of its sessions is listed, as between a job's end and
    /// the saved list that names it.
    pub(super) fn keep_folds(&mut self, families: &Families) {
        let rows = &self.rows;
        let position = |id: &SessionKey| rows.iter().position(|row| row.id == *id);
        let top = |id: &SessionKey| position(id).is_some_and(|ix| families.starter(ix).is_none());
        self.open_folds.retain(top);
        self.open_settled.retain(top);
        let Some(shown) = self.on_screen.as_mut().filter(|shown| !shown.revealed) else {
            return;
        };
        if let Some(starter) = position(&shown.id).and_then(|ix| families.starter(ix)) {
            self.open_folds.insert(rows[starter].id.clone());
            shown.revealed = true;
        }
    }

    /// The sessions started under top row `top`, never a subagent, that
    /// the filter shows and that match the search, or whose starter does,
    /// by `passes`: those its fold draws, then those away from it
    /// ([`Row::away`]), which its settled line holds instead, but for a
    /// search, which opens every shelf.
    pub(super) fn under(
        &self,
        families: &Families,
        top: usize,
        passes: &[Passes],
    ) -> (Vec<usize>, Vec<usize>) {
        let searching = !self.query.is_empty();
        families
            .members(top)
            .iter()
            .copied()
            .filter(|&ix| {
                !self.rows[ix].is_delegated()
                    && passes[ix].filter
                    && (passes[ix].search || passes[top].search)
            })
            .partition(|&ix| !self.rows[ix].away() || searching)
    }

    /// Whether top row `top`'s family shows, by `passes`: when its starter
    /// passes the filter and the search, or any session under it shows,
    /// or is on screen; a holder's only for its sessions, settled ones too.
    pub(super) fn family_shows(&self, families: &Families, top: usize, passes: &[Passes]) -> bool {
        let (drawn, away) = self.under(families, top, passes);
        if self.rows[top].holder.is_some() {
            return !drawn.is_empty() || !away.is_empty();
        }
        passes[top].both() || !drawn.is_empty() || away.iter().any(|&ix| self.is_on_screen(ix))
    }

    /// Pushes the fold line under top row `top` when its fold draws any of
    /// the sessions under it ([`Self::under`]), then, while it's open,
    /// those, laid out on its shelf; then, unless the fold is closed, the
    /// settled line over those away from it, with them while that is open
    /// or the session on screen is one of them. With none to draw, the
    /// settled line stands alone under the starter.
    pub(super) fn push_family(
        &self,
        items: &mut Vec<Item>,
        families: &Families,
        top: usize,
        passes: &[Passes],
    ) {
        let (drawn, away) = self.under(families, top, passes);
        let fold = (!drawn.is_empty()).then(|| self.push_fold(items, drawn, top, passes));
        if away.is_empty() || fold == Some(Fold::Closed) {
            return;
        }
        let settled = if away.iter().any(|&ix| self.is_on_screen(ix)) {
            Fold::Showing
        } else {
            self.settled_fold(top)
        };
        items.push(Item::Settled(SettledLine {
            starter: top,
            count: away.len(),
            fold: settled,
        }));
        if settled != Fold::Closed {
            items.extend(away.into_iter().map(|ix| self.child_item(top, ix)));
        }
    }

    /// Where top row `top`'s settled line, or a lead's done line, is when
    /// nothing holds it open: as the user left it ([`Self::toggle_settled`]).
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

    /// Row `ix`, under top row `top` on the active shelf: a holder's session
    /// on two lines, else a child's line.
    fn child_item(&self, top: usize, ix: usize) -> Item {
        match self.rows[top].holder {
            Some(_) => Item::Held(ix),
            None => Item::Child(ix),
        }
    }

    /// Pushes the fold line under top row `top` over `drawn`, the sessions
    /// its fold draws, then those while it is open; returns the fold.
    fn push_fold(
        &self,
        items: &mut Vec<Item>,
        mut drawn: Vec<usize>,
        top: usize,
        passes: &[Passes],
    ) -> Fold {
        let starter = &self.rows[top];
        if starter.shelf == Shelf::Active {
            // Stable, so sessions that tie keep their order, newest first.
            drawn.sort_by_key(|&ix| self.rows[ix].attention());
        }
        let fold = match (passes[top].both(), self.open_folds.contains(&starter.id)) {
            (false, _) => Fold::Showing,
            (true, true) => Fold::Open,
            (true, false) => Fold::Closed,
        };
        items.push(Item::Fold(FoldLine {
            starter: top,
            counts: Counts::of(drawn.iter().map(|&ix| &self.rows[ix]), starter.kind),
            fold,
        }));
        if fold != Fold::Closed {
            items.extend(drawn.into_iter().map(|ix| match starter.shelf {
                Shelf::Active => self.child_item(top, ix),
                Shelf::Snoozed | Shelf::Settled => Item::Shelved(ix),
            }));
        }
        fold
    }
}

/// For each of `rows`, given as its session and the session that started
/// it, the index of the row it folds under: the top-most up its parents
/// that `rows` holds, or `None` for a row that sits on its own. A parent
/// `rows` lacks ends the walk, as one on another machine does: a key
/// names its machine. A row whose parents loop sits on its own.
fn starters(rows: &[(&SessionKey, Option<&SessionKey>)]) -> Vec<Option<usize>> {
    let index: HashMap<&SessionKey, usize> = rows
        .iter()
        .enumerate()
        .map(|(ix, &(id, _))| (id, ix))
        .collect();
    let parent = |ix: usize| rows[ix].1.and_then(|parent| index.get(parent).copied());
    (0..rows.len())
        .map(|ix| {
            let mut seen = HashSet::from([ix]);
            let mut top = None;
            let mut next = parent(ix);
            while let Some(up) = next {
                if !seen.insert(up) {
                    return None;
                }
                top = Some(up);
                next = parent(up);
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
    fn a_row_folds_under_the_top_most_starter_the_list_holds() {
        let there = SessionKey::new(MachineId::remote("box"), "lead".into());
        // Each row's session, and the session that started it.
        let table: [(&str, Option<&str>, Option<usize>); 8] = [
            ("lead", None, None),
            ("mid", Some("lead"), Some(0)),
            // Two levels down, it still folds under the top.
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
        assert_eq!(starters(&rows), expected);
    }

    /// A session's children are those it started itself, not those they
    /// started in turn, which fold under the same top row; a starter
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
    }

    /// Sessions a session started fold under it, on its shelf: a settled
    /// family stays settled together, dated by its newest session, until
    /// one of it is busy, a session with no saved row yet included, which
    /// makes it active. It ranks by its most pressing session, and its fold
    /// line counts who asks, who is Done and who works. The session on
    /// screen opens the fold it is under once the list knows its starter.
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
        assert_eq!(shown(&list), ["Other", "Lead", "› 2 agents", "Solo"]);
        mark(&mut list, "lead", SessionMark::Done { at: 10 });
        mark(&mut list, "solo", SessionMark::Done { at: 10 });
        rebuild(&mut list, 10);
        assert_eq!(shown(&list), ["Other", "~", "[Settled 2]"]);
        list.toggle(Shelf::Settled);
        list.toggle_fold(&id("lead"));
        rebuild(&mut list, 10);
        // Newer than Solo by its newest session, though Lead itself isn't.
        let settled = ["Lead", "⌄ 2 agents", "  Test", "  Write", "Solo"];
        assert_eq!(shown(&list)[3..], settled);

        let asks = JobSession {
            parent: Some(id("lead")),
            ..job("w3", JobActivity::Waiting, None)
        };
        let writes = job("w1", JobActivity::Working, None);
        list.set_jobs(&here(), vec![asks, writes], Instant::now(), 11);
        rebuild(&mut list, 11);
        let asking = [
            "Lead",
            "⌄ 3 agents, 1 waiting, 1 working",
            "  job w3",
            "  Test",
            "  Write",
        ];
        assert_eq!(shown(&list)[..5], asking);
        assert_eq!(shown(&list)[5..], ["Other", "~", "[Settled 1]", "Solo"]);

        // Write's turn ends off screen while Test works: the line counts
        // both, and Done ranks the family over Other at rest.
        let testing = || job("w2", JobActivity::Working, None);
        list.set_seen(&here(), ended(&["w1"]));
        list.set_jobs(&here(), vec![testing()], Instant::now(), 12);
        list.toggle_fold(&id("lead"));
        rebuild(&mut list, 12);
        assert_eq!(
            shown(&list)[..3],
            ["Lead", "› 2 agents, 1 done, 1 working", "Other"]
        );

        // On screen before the list says who started it, it shows on its
        // own until a poll says, which opens the fold.
        list.set_on_screen(Some(&id("w4")));
        let unknown = job("w4", JobActivity::Working, None);
        list.set_jobs(&here(), vec![testing(), unknown], Instant::now(), 13);
        rebuild(&mut list, 13);
        assert_eq!(
            shown(&list)[..4],
            ["Lead", "› 2 agents, 1 done, 1 working", "Other", "job w4"]
        );
        let known = JobSession {
            parent: Some(id("lead")),
            ..job("w4", JobActivity::Working, None)
        };
        list.set_jobs(&here(), vec![testing(), known], Instant::now(), 14);
        rebuild(&mut list, 14);
        let revealed = [
            "Lead",
            "⌄ 3 agents, 1 done, 2 working",
            "  Write",
            "  job w4",
            "  Test",
        ];
        assert_eq!(shown(&list)[..5], revealed);
    }

    /// On the active shelf, a session that is settled or snoozed on its own,
    /// as rho settles one when its last linked pull request merges, leaves
    /// its family's fold for the settled line at its end: the fold neither
    /// draws nor counts it, its line says
    /// nothing of it, it doesn't rank the family, and it isn't on the
    /// active list that the title's count reads. A search finds it in the
    /// fold; while it is on screen, as when settled there, the settled line
    /// is held open over it and the fold still leaves it out; the end of its
    /// snooze or new activity brings it back, by its shelf's rule; a family
    /// off the active shelf shows all of it, and so does one snoozed
    /// together that a busy session wakes.
    #[test]
    fn a_session_settled_on_its_own_leaves_its_active_familys_fold() {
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
        list.toggle_fold(&id("lead"));
        rebuild(&mut list, 100);
        // Test's Done would rank Lead over Other.
        let away = ["Other", "Lead", "⌄ 1 agents", "  Write", "› 2 settled"];
        assert_eq!(shown(&list), away);
        let active: Vec<&str> = list
            .rows()
            .filter(|row| row.shelf == Shelf::Active && !row.away())
            .map(|row| row.id.id.as_str())
            .collect();
        assert_eq!(active, ["other", "w1", "lead"]);

        list.set_query("test");
        rebuild(&mut list, 100);
        assert_eq!(shown(&list), ["Lead", "• 1 agents, 1 done", "  Test"]);
        list.set_query("");
        // Opened from elsewhere, as from the lead's Agents, until another
        // is.
        list.set_on_screen(Some(&id("w2")));
        rebuild(&mut list, 100);
        let opened = [
            "Other",
            "Lead",
            "⌄ 1 agents",
            "  Write",
            "• 2 settled",
            "  Review",
            "  Test",
        ];
        assert_eq!(shown(&list), opened);
        list.set_on_screen(Some(&id("other")));
        rebuild(&mut list, 100);
        assert_eq!(shown(&list), away);
        list.set_on_screen(None);
        rebuild(&mut list, 200);
        let woke = [
            "Other",
            "Lead",
            "⌄ 2 agents",
            "  Review",
            "  Write",
            "› 1 settled",
        ];
        assert_eq!(shown(&list), woke);

        list.set_jobs(&here(), vec![testing()], Instant::now(), 210);
        list.set_jobs(&here(), Vec::new(), Instant::now(), 211);
        rebuild(&mut list, 211);
        let back = [
            "Lead",
            "⌄ 3 agents, 1 done",
            "  Test",
            "  Review",
            "  Write",
            "Other",
        ];
        assert_eq!(shown(&list), back);

        // Test merges again, and Lead settles.
        mark(&mut list, "w2", SessionMark::Done { at: 300 });
        mark(&mut list, "lead", SessionMark::Done { at: 300 });
        list.toggle(Shelf::Settled);
        rebuild(&mut list, 300);
        let settled = [
            "[Settled 1]",
            "Lead",
            "⌄ 3 agents, 1 done",
            "  Review",
            "  Test",
            "  Write",
        ];
        assert_eq!(shown(&list)[2..], settled);

        // Snoozed together, then woken by Write's turn.
        for snoozed in ["lead", "w1", "w2", "w3"] {
            mark(&mut list, snoozed, SessionMark::Snoozed { until: 1000 });
        }
        let writes = job("w1", JobActivity::Working, None);
        list.set_jobs(&here(), vec![writes], Instant::now(), 310);
        rebuild(&mut list, 310);
        let woken = [
            "Lead",
            "⌄ 3 agents, 1 done, 1 working",
            "  Test",
            "  Review",
            "  Write",
        ];
        assert_eq!(shown(&list)[..5], woken);
    }

    /// An active family whose sessions are all settled on their own shows
    /// no fold line, only the settled line, which opens into them.
    #[test]
    fn a_family_of_only_settled_sessions_shows_its_settled_line_alone() {
        let mut list = SessionList::default();
        let merged = SavedSession {
            mark: Some(SessionMark::Done { at: 5 }),
            ..started("w1", "Write", 4, "lead")
        };
        list.set_saved(&here(), vec![saved("lead", Some("Lead"), 6), merged]);
        rebuild(&mut list, 10);
        assert_eq!(shown(&list), ["Lead", "› 1 settled"]);
        list.toggle_settled(&id("lead"));
        rebuild(&mut list, 10);
        assert_eq!(shown(&list), ["Lead", "⌄ 1 settled", "  Write"]);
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

    /// A search or a filter that shows only sessions a session started
    /// shows their starter with the fold held open and only those sessions;
    /// one that shows the starter shows the rest of its family the filter
    /// shows, folded as the user left it.
    #[test]
    fn a_search_that_matches_a_member_shows_its_starter_with_the_fold_open() {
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
        let relist = |list: &mut SessionList| {
            let roots = |ix: usize| match ix {
                0 => ("atlas", Path::new("/w")),
                _ => ("srv", Path::new("/srv")),
            };
            list.rebuild(10, &HashSet::new(), super::super::tests::named(roots));
        };
        list.set_query("write");
        relist(&mut list);
        let write = ["Plan the release", "• 1 agents", "  Write the parser"];
        assert_eq!(shown(&list), write);
        assert_eq!(list.count(Shelf::Active), 1);

        list.set_query("plan");
        relist(&mut list);
        assert_eq!(shown(&list), ["Plan the release", "› 2 agents"]);

        // Kept to the starter's project: only Write folds under it, and
        // the line says nothing of Test, which asks out of sight.
        list.set_query("");
        let asks = job("w2", JobActivity::Waiting, None);
        list.set_jobs(&here(), vec![asks], Instant::now(), 10);
        let mut filter = Filter::default();
        filter.toggle_project(&Place::new(here(), "/w"));
        list.set_filter(filter.clone());
        relist(&mut list);
        assert_eq!(
            shown(&list),
            ["Plan the release", "› 1 agents", "Other work"]
        );

        // Kept to another project, the starter shows only for Test.
        filter.toggle_project(&Place::new(here(), "/w"));
        filter.toggle_project(&Place::new(here(), "/srv"));
        list.set_filter(filter);
        relist(&mut list);
        let srv = [
            "Plan the release",
            "• 1 agents, 1 waiting",
            "  Test the parser",
        ];
        assert_eq!(shown(&list), srv);
    }

    /// A session's subagents show nowhere in the list, not under it, not
    /// in its fold line's count, and not for a search of their titles, while
    /// the session it started shows under it; its children are still both,
    /// for its Agents tab. A subagent that asks ranks its family first. One whose parent the list doesn't
    /// hold isn't listed at all, with all under it. An old finished run, as
    /// the daemon keeps, doesn't wake a settled family.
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
        list.toggle_fold(&id("lead"));
        rebuild(&mut list, 13);
        assert_eq!(shown(&list), ["Lead", "⌄ 1 agents", "  Write", "Other"]);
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
