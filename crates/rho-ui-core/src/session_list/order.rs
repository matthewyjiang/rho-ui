//! The order the user makes: of the bots, of the leads, and of the pinned
//! sessions. Every row there has a [`RowPlace`], which its daemon keeps, and a
//! move gives the row moved a new one between its neighbours', so it writes to
//! that row's machine alone. A lead nobody moved has the place of when it was
//! made, so new ones come in on top.
//!
//! A row is [lifted](SessionList::lift), [carried](SessionList::carry) from
//! [`Spot`] to spot, and [let go](SessionList::let_go). Meanwhile the list
//! stays as it was, with that row where it would land, whatever its sessions
//! do: rows that come wait, and none moves.

use std::{cmp::Reverse, collections::HashMap};

use super::{family::Families, shelf::Shelf, Family, Item, Row, SessionList};
use crate::{BotId, Kind, MachineId, RowPlace, SessionKey, SessionMark, TurnInstant};

/// Where a lifted row would land.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Spot {
    /// Under so many of the rows the user ordered: the pinned sessions, the
    /// leads, or the bots.
    Own(usize),
    /// Unpinned, where the list puts it by itself.
    Automatic,
}

/// Where unpinning takes a row that doesn't stay in its section.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Elsewhere {
    /// Its session has been at work a while.
    Working,
    /// Only its pin kept it listed ([`Row::left_channel`]).
    Settled,
}

/// Which way the keyboard moves a row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// Towards the top.
    Up,
    /// Towards the end.
    Down,
}

/// What letting a row go changes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Landing {
    /// Pin the session at this place, or move it there.
    Pin(RowPlace),
    /// Unpin the session.
    Unpin,
    /// Move the lead to this place.
    Lead(RowPlace),
    /// Move the bot to this place.
    Bot(RowPlace),
}

/// The rows a row moves among.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Among {
    /// All of them in the user's order, the earliest place on top.
    Bots,
    /// All of them in the user's order, the latest place on top.
    Leads,
    /// Those pinned in the user's order, the latest place on top, and the
    /// rest in the list's own under them.
    Sessions,
}

/// An item of the list as it was when a row was lifted. Rows are looked up
/// again at each rebuild, which may reorder them.
#[derive(Clone, Debug)]
enum Held {
    Draft(u64),
    Row(fn(usize) -> Item, SessionKey),
    Line(Item),
}

/// The row the user moves, and the list it moves in.
#[derive(Debug)]
pub(super) struct Lift {
    id: SessionKey,
    item: fn(usize) -> Item,
    /// The list without the row.
    others: Vec<Held>,
    /// Where in `others` the rows it moves among begin.
    start: usize,
    /// The places of those the user ordered, which come first.
    own: Vec<RowPlace>,
    /// How many of the rows it moves among come before it once it is
    /// unpinned, or where it leaves them for.
    automatic: Result<usize, Elsewhere>,
    among: Among,
    from: Spot,
    to: Spot,
}

impl Row {
    /// Whether the user can pin it, as a menu or by moving it. Leads have no
    /// pin, as they all stay where the user puts them.
    pub fn can_pin(&self) -> bool {
        self.among() == Among::Sessions && self.can_mark()
    }

    /// Whether its daemon keeps a mark and a place for it, apart from any
    /// other row's.
    fn can_mark(&self) -> bool {
        matches!(self.family, Family::Top(_)) && self.saved && !self.left_channel()
    }

    fn among(&self) -> Among {
        match self.kind {
            _ if self.bot.is_some() => Among::Bots,
            Kind::Lead => Among::Leads,
            Kind::Session => Among::Sessions,
        }
    }

    /// The mark that says which shelf it is on. A pin that an earlier rho-ui
    /// left on a lead only keeps it as of then.
    pub(super) fn shelf_mark(&self) -> Option<SessionMark> {
        match self.mark {
            Some(SessionMark::Pinned { at }) if self.kind == Kind::Lead => {
                Some(SessionMark::Kept { at })
            }
            mark => mark,
        }
    }

    /// The place it has among the leads, if it heads a family as one. An
    /// earlier Rho doesn't say when it was made: it goes by its last activity
    /// then.
    pub(super) fn lead_place(&self) -> Option<RowPlace> {
        let is_lead = self.among() == Among::Leads && matches!(self.family, Family::Top(_));
        let since = || {
            let at = (self.created).unwrap_or_else(|| self.updated.map_or(0, unix));
            RowPlace::since(at, self.id.id.as_str())
        };
        is_lead.then(|| self.place.clone().unwrap_or_else(since))
    }

    /// Whether it settles as soon as it is unpinned.
    fn settles_unpinned(&self) -> bool {
        let busy = matches!(self.family, Family::Top(marks) if marks.busy);
        self.in_channel && self.saved && !busy
    }

    /// The place it has among the pinned sessions, if it is one of them.
    pub(super) fn pinned_place(&self) -> Option<RowPlace> {
        if self.among() != Among::Sessions {
            return None;
        }
        let Some(SessionMark::Pinned { at }) = self.mark else {
            return None;
        };
        let since = || RowPlace::since(at, self.id.id.as_str());
        Some(self.place.clone().unwrap_or_else(since))
    }
}

/// A time of the sidebar's clock, which counts in `i64`, as a place has it.
pub(super) fn unix(time: i64) -> u64 {
    u64::try_from(time).unwrap_or_default()
}

/// The place of the bot `id`, whose chat is `chat` and whose daemon says it
/// is at `place`. Before places, a daemon says none, and before it could have
/// several bots, no `id`.
fn bot_place(id: Option<&BotId>, chat: &SessionKey, place: Option<&RowPlace>) -> RowPlace {
    let since = || RowPlace::since(0, id.map_or(chat.id.as_str(), BotId::as_str));
    place.cloned().unwrap_or_else(since)
}

impl SessionList {
    /// Whether the user can move `row`: a bot or an active lead listed with
    /// others, or a session of the active list that can be pinned, not one
    /// under Working or put away. Not while a search lists what it finds.
    pub fn can_lift(&self, row: &Row) -> bool {
        let among = row.among();
        let listed = (self.items.iter()).filter(|item| match **item {
            Item::Session(ix) | Item::Lead(ix) => self.rows[ix].among() == among,
            _ => false,
        });
        let has_others = listed.take(2).count() == 2;
        let is_active = row.can_mark() && row.shelf == Shelf::Active;
        self.query.is_empty()
            && match among {
                Among::Bots => has_others,
                Among::Leads => has_others && is_active,
                Among::Sessions => is_active && !self.is_under_working(row),
            }
    }

    /// Lifts the row of `id`, as [`Self::can_lift`] lets it, and holds the
    /// list as it is until [`Self::let_go`]. Returns whether it did.
    pub fn lift(&mut self, id: &SessionKey, clock: TurnInstant) -> bool {
        let of = |item: &Item| match *item {
            Item::Session(ix) | Item::Lead(ix) => Some(ix),
            _ => None,
        };
        let Some(at) = (self.items.iter()).position(|item| {
            of(item).is_some_and(|ix| self.rows[ix].id == *id && self.can_lift(&self.rows[ix]))
        }) else {
            return false;
        };
        let lifted = self.items[at];
        let Some(ix) = of(&lifted) else {
            return false;
        };
        let among = self.rows[ix].among();
        let beside = |item: &Item| {
            std::mem::discriminant(item) == std::mem::discriminant(&lifted)
                && of(item).is_some_and(|other| self.rows[other].among() == among)
        };
        let start = self.items.iter().position(beside).unwrap_or(at);
        let others: Vec<usize> = (self.items.iter())
            .filter(|item| beside(item) && **item != lifted)
            .filter_map(of)
            .collect();
        let own: Vec<RowPlace> = (others.iter())
            .filter_map(|&other| self.place_among(&self.rows[other], among))
            .collect();
        let families = Families::of(&self.rows);
        let automatic = if among != Among::Sessions {
            Ok(own.len())
        } else if self.goes_to_working(&families, ix, clock) {
            Err(Elsewhere::Working)
        } else if self.rows[ix].settles_unpinned() {
            Err(Elsewhere::Settled)
        } else {
            let sorts = |ix: usize| {
                let rank = self.sorts_by(ix);
                (rank.map(|rank| (rank.attention, Reverse(rank.updated))), ix)
            };
            let before = |other: &&usize| sorts(**other) < sorts(ix);
            Ok(own.len() + others[own.len()..].iter().filter(before).count())
        };
        let from = if self.place_among(&self.rows[ix], among).is_some() {
            Spot::Own(at - start)
        } else {
            Spot::Automatic
        };
        let hold = |item: &Item| match *item {
            Item::Draft(ix) => Held::Draft(self.drafts[ix].id),
            Item::Session(ix) => Held::Row(Item::Session, self.rows[ix].id.clone()),
            Item::Lead(ix) => Held::Row(Item::Lead, self.rows[ix].id.clone()),
            Item::Shelved(ix) => Held::Row(Item::Shelved, self.rows[ix].id.clone()),
            line => Held::Line(line),
        };
        self.lift = Some(Lift {
            id: id.clone(),
            item: match lifted {
                Item::Lead(_) => Item::Lead,
                _ => Item::Session,
            },
            others: (self.items.iter())
                .filter(|item| **item != lifted)
                .map(hold)
                .collect(),
            start,
            own,
            automatic,
            among,
            from,
            to: from,
        });
        true
    }

    /// The row lifted, and where it would land.
    pub fn lifted(&self) -> Option<(&SessionKey, Spot)> {
        self.lift.as_ref().map(|lift| (&lift.id, lift.to))
    }

    /// Where the lifted row, let go now, goes instead of a spot in its
    /// section.
    pub fn lands_elsewhere(&self) -> Option<Elsewhere> {
        let lift = self.lift.as_ref()?;
        (lift.automatic.err()).filter(|_| lift.to == Spot::Automatic)
    }

    /// The items around the lifted row: where those it moves among begin,
    /// without it, and how many of them the user ordered.
    pub fn lifted_among(&self) -> Option<(usize, usize)> {
        let lift = self.lift.as_ref()?;
        Some((lift.start, lift.own.len()))
    }

    /// Carries the lifted row to `to`, or to the nearest spot it can have.
    /// Returns whether that moved it.
    pub fn carry(&mut self, to: Spot) -> bool {
        let Some(lift) = &mut self.lift else {
            return false;
        };
        let to = match to {
            Spot::Own(ix) => Spot::Own(ix.min(lift.own.len())),
            Spot::Automatic if lift.among != Among::Sessions => Spot::Own(lift.own.len()),
            Spot::Automatic => Spot::Automatic,
        };
        let moved = lift.to != to;
        lift.to = to;
        self.hold();
        moved
    }

    /// Ends the move, and says what it changes, if anything: that the row
    /// stays where it was is no change. The list needs a rebuild after it.
    /// `now` is in Unix seconds.
    pub fn let_go(&mut self, now: u64) -> Option<Landing> {
        let lift = self.lift.take()?;
        if lift.to == lift.from {
            return None;
        }
        let Spot::Own(ix) = lift.to else {
            return Some(Landing::Unpin);
        };
        let id = lift.id.id.as_str();
        let above = ix.checked_sub(1).map(|ix| &lift.own[ix]);
        // Next to the row above it, whatever a filter hides between that
        // and the one below.
        if lift.among == Among::Bots {
            let owner = self.row(&lift.id).and_then(|row| row.bot_id.as_ref());
            let below = (self.others_placed(&lift.id, lift.among))
                .filter(|place| above.is_none_or(|above| place > above))
                .min();
            let id = owner.map_or(id, BotId::as_str);
            return RowPlace::between(above, below.as_ref(), id).map(Landing::Bot);
        }
        let place = match above {
            None => Some(self.top_among(lift.among, &lift.id, now)),
            Some(above) => {
                let others = self.others_placed(&lift.id, lift.among);
                let below = others.filter(|place| place < above).max();
                RowPlace::between(below.as_ref(), Some(above), id)
            }
        };
        place.map(if lift.among == Among::Leads {
            Landing::Lead
        } else {
            Landing::Pin
        })
    }

    /// Ends the move without a change. The list needs a rebuild after it.
    pub fn put_back(&mut self) {
        self.lift = None;
    }

    /// Moves the row of `id` by one, as the keyboard does. Up from the
    /// automatic order it goes last among the pinned, and down from there it
    /// is unpinned. The list needs a rebuild after it.
    pub fn step(
        &mut self,
        id: &SessionKey,
        step: Step,
        clock: TurnInstant,
        now: u64,
    ) -> Option<Landing> {
        if !self.lift(id, clock) {
            return None;
        }
        let lift = self.lift.as_mut()?;
        let last = lift.own.len();
        lift.to = match (lift.from, step) {
            (Spot::Own(ix), Step::Up) => Spot::Own(ix.saturating_sub(1)),
            (Spot::Own(ix), Step::Down) if ix < last => Spot::Own(ix + 1),
            // Nor may a key settle a session that can't be pinned again.
            (Spot::Own(ix), Step::Down)
                if lift.among != Among::Sessions || lift.automatic == Err(Elsewhere::Settled) =>
            {
                Spot::Own(ix)
            }
            (Spot::Automatic, Step::Up) => Spot::Own(last),
            (_, Step::Down) => Spot::Automatic,
        };
        self.let_go(now)
    }

    /// The place on top of every pinned session but `id`, for `id` pinned at
    /// `now`: past one ahead of the clock too, as when another machine's
    /// differs.
    pub fn top_place(&self, id: &SessionKey, now: u64) -> RowPlace {
        self.top_among(Among::Sessions, id, now)
    }

    fn top_among(&self, among: Among, id: &SessionKey, now: u64) -> RowPlace {
        let own = id.id.as_str();
        let last = self.others_placed(id, among).max();
        let past = RowPlace::between(last.as_ref(), None, own);
        let latest = RowPlace::since(now, own);
        past.map_or(latest.clone(), |past| past.max(latest))
    }

    /// The places of the rows `among` holds but `id`, hidden ones included.
    fn others_placed<'a>(
        &'a self,
        id: &'a SessionKey,
        among: Among,
    ) -> impl Iterator<Item = RowPlace> + 'a {
        let others = self.rows.iter().filter(move |row| row.id != *id);
        others.filter_map(move |row| self.place_among(row, among))
    }

    /// The place the user's order of `among` gives `row`, if it is in it.
    fn place_among(&self, row: &Row, among: Among) -> Option<RowPlace> {
        match among {
            Among::Bots => self.place_of_bot(row),
            Among::Leads => row.lead_place(),
            Among::Sessions => row.pinned.clone(),
        }
    }

    /// Where the bot whose chat `row` is stands, if it is one's.
    fn place_of_bot(&self, row: &Row) -> Option<RowPlace> {
        row.bot?;
        let bot = self.bots.get(&row.id.machine)?.get(&row.bot_id)?;
        Some(bot_place(row.bot_id.as_ref(), &row.id, bot.place.as_ref()))
    }

    /// Pins session `id` at `place`, as the user just did, until the
    /// daemon's list says what it saved. Returns whether its row changed;
    /// the list needs a rebuild after it.
    pub fn pin_at(&mut self, id: &SessionKey, place: RowPlace, now: u64) -> bool {
        let Some(row) = self.rows.iter_mut().find(|row| row.id == *id) else {
            return false;
        };
        if !matches!(row.mark, Some(SessionMark::Pinned { .. })) {
            row.mark = Some(SessionMark::Pinned { at: now });
        }
        self.place_at(id, place)
    }

    /// Puts session `id` at `place`, as the user just did, until the daemon's
    /// list says what it saved. Returns whether that moved it; the list needs
    /// a rebuild after it.
    pub fn place_at(&mut self, id: &SessionKey, place: RowPlace) -> bool {
        let Some(row) = self.rows.iter_mut().find(|row| row.id == *id) else {
            return false;
        };
        let place = Some(place);
        let changed = row.place != place;
        row.place = place;
        changed
    }

    /// Each bot's chat, in the bots' order, with its machine.
    pub(super) fn ordered_bots(&self) -> Vec<SessionKey> {
        let mut bots: Vec<(RowPlace, &MachineId, SessionKey)> = (self.bots.iter())
            .flat_map(|(machine, roster)| {
                roster.iter().map(move |(id, bot)| {
                    let chat = super::bot::chat_key(machine, id.as_ref(), bot);
                    let place = bot_place(id.as_ref(), &chat, bot.place.as_ref());
                    (place, machine, chat)
                })
            })
            .collect();
        bots.sort_by(|a, b| (&a.0, a.1).cmp(&(&b.0, b.1)));
        bots.into_iter().map(|(.., chat)| chat).collect()
    }

    /// Puts the list back as it was when a row was lifted, with that row
    /// where it would land. The move ends if that row is gone, or one above
    /// the end of those the user ordered is, by which its spots are counted.
    pub(super) fn hold(&mut self) {
        let Some(lift) = &self.lift else {
            return;
        };
        let rows: HashMap<&SessionKey, usize> = (self.rows.iter().enumerate())
            .map(|(ix, row)| (&row.id, ix))
            .collect();
        let is_gone = |held: &Held| match held {
            Held::Draft(id) => self.drafts.iter().all(|draft| draft.id != *id),
            Held::Row(_, id) => !rows.contains_key(id),
            Held::Line(_) => false,
        };
        let counted = &lift.others[..lift.start + lift.own.len()];
        let lifted = match rows.get(&lift.id) {
            Some(&ix) if !counted.iter().any(is_gone) => ix,
            _ => {
                self.lift = None;
                return;
            }
        };
        let at = match lift.to {
            Spot::Own(ix) => Some(ix),
            Spot::Automatic => lift.automatic.ok(),
        };
        let at = at.map(|at| lift.start + at);
        let mut items = Vec::with_capacity(lift.others.len() + 1);
        for (ix, held) in lift.others.iter().enumerate() {
            if at == Some(ix) {
                items.push((lift.item)(lifted));
            }
            items.extend(match held {
                Held::Draft(id) => (self.drafts.iter())
                    .position(|draft| draft.id == *id)
                    .map(Item::Draft),
                Held::Row(item, id) => rows.get(id).map(|&ix| item(ix)),
                Held::Line(line) => Some(*line),
            });
        }
        if at == Some(lift.others.len()) {
            items.push((lift.item)(lifted));
        }
        // A lead may have left the leads meanwhile.
        let families = Families::of(&self.rows);
        for item in &items {
            if let Item::Lead(ix) = *item {
                if !self.lead_trees.contains_key(&ix) {
                    let tree = self.tree_of(&families, ix);
                    self.lead_trees.insert(ix, tree);
                }
            }
        }
        self.items = items;
    }
}

#[cfg(test)]
#[path = "order_tests.rs"]
mod tests;
