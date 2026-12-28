//! Which active rows show under Working, and where a row stays while its
//! session is at work.
//!
//! A turn moves its row there once it has run for [`MOVES_AFTER`], by the
//! turn's own start, so that every rho-ui of a daemon agrees and a restart
//! changes nothing. Until then the row stays where it was. What the user
//! must see brings it back at once. A row stays where it is while it is the
//! one on screen or the user acts on it, and a machine's rows do while its
//! daemon is gone.

use std::{
    collections::{HashMap, HashSet},
    iter,
    time::Duration,
};

use crate::{Kind, SessionKey, TurnInstant};

use super::{
    family::{Families, FamilyMarks, Rank},
    headline::Headline,
    shelf::Shelf,
    Activity, Attention, Family, Part, Row, SessionList, Status,
};

/// How long a turn runs before its row moves. Of 176 turns of agents on one
/// daemon, 27% ended within 20 s, 31% within 30 s and 40% within 60 s: a
/// longer wait spares few more rows the way there and back.
const MOVES_AFTER: Duration = Duration::from_secs(20);

/// Where a row was as of the last rebuild.
#[derive(Clone, Copy, Debug)]
struct Spot {
    /// What it sorts by: while it works, what it did before.
    rank: Rank,
    working: bool,
}

#[derive(Debug, Default)]
pub(super) struct Spots {
    /// Those of the active main sessions their daemons list.
    rows: HashMap<SessionKey, Spot>,
    moves_in: Option<Duration>,
}

impl SessionList {
    /// How long after the last rebuild a turn has run long enough to move
    /// its row, which takes another: the first to, of all that will.
    pub fn moves_in(&self) -> Option<Duration> {
        self.spots.moves_in
    }

    /// When the turn that `row` says is Working began: its session's own,
    /// else the one under it that has run the longest by `clock`.
    pub fn turn_since(&self, row: &Row, clock: TurnInstant) -> Option<TurnInstant> {
        let Headline::Is(Status::Working(_)) = self.headline(row) else {
            return None;
        };
        let since = |row: &Row| match row.activity {
            Activity::Working(since) => since,
            _ => None,
        };
        since(row).or_else(|| {
            self.agents_of(&row.id)
                .filter_map(since)
                .max_by_key(|since| clock.saturating_duration_since(*since))
        })
    }

    /// Keeps the rows of `ids` where they are, as the user acts on them, at
    /// each rebuild until told others.
    pub fn set_in_use(&mut self, ids: HashSet<SessionKey>) {
        self.in_use = ids;
    }

    /// Where row `ix` is drawn: with its main session, if that works.
    pub(super) fn part_of(&self, families: &Families, ix: usize) -> Part {
        let top = &self.rows[families.starter(ix).unwrap_or(ix)];
        if self.is_under_working(top) {
            Part::Working
        } else {
            top.shelf.into()
        }
    }

    /// Whether the main session `row` is under Working.
    pub(super) fn is_under_working(&self, row: &Row) -> bool {
        self.spots
            .rows
            .get(&row.id)
            .is_some_and(|spot| spot.working)
    }

    /// Whether the user has row `ix`, or one of the family it heads, on
    /// screen or acts on it.
    pub(super) fn stays_shown(&self, families: &Families, ix: usize) -> bool {
        iter::once(&ix)
            .chain(families.members(ix))
            .any(|&ix| self.is_on_screen(ix) || self.in_use.contains(&self.rows[ix].id))
    }

    /// What row `ix` sorts by in its part, if it lists there. One at work
    /// sorts as it did before, to not move meanwhile, unless a search or
    /// filter lists each match with its own rank.
    pub(super) fn sorts_by(&self, ix: usize) -> Option<Rank> {
        let row = &self.rows[ix];
        let spot = (self.spots.rows.get(&row.id)).filter(|_| self.is_grouped());
        spot.map(|spot| spot.rank).or_else(|| self.rank(row))
    }

    /// Whether the active row `ix` would show under Working by `clock` if it
    /// weren't pinned.
    pub(super) fn goes_to_working(
        &self,
        families: &Families,
        ix: usize,
        clock: TurnInstant,
    ) -> bool {
        let row = &self.rows[ix];
        matches!(row.family, Family::Top(marks) if runs(row, marks))
            && !self.stays_shown(families, ix)
            && self.due_in(families, ix, clock).is_none()
    }

    /// Works out each active row's spot as of `clock` from its last one.
    pub(super) fn place(&mut self, families: &Families, clock: TurnInstant) {
        let last = std::mem::take(&mut self.spots.rows);
        let mut spots = Spots::default();
        for (ix, row) in self.rows.iter().enumerate() {
            let Family::Top(marks) = row.family else {
                continue;
            };
            // A bot heads the list, whatever it and its channels do.
            if row.bot.is_some() {
                continue;
            }
            let was = last.get(&row.id);
            // Its daemon's end is no news, but for a question that a view of
            // the session knows of. Without its background work, a turn that
            // ended reads as Done.
            let gone =
                marks.rank.attention > Attention::Asks && self.lost.contains(&row.id.machine);
            // A snoozed session is active only while it works, so one lost
            // at work is no longer.
            let shelved =
                row.shelf != Shelf::Active && !(gone && was.is_some_and(|was| was.working));
            // No list will ever date a subagent, which stays out of Working
            // while its parent isn't there.
            if shelved || !row.saved && row.is_delegated() {
                continue;
            }
            let runs = runs(row, marks);
            let used = self.stays_shown(families, ix);
            let held = runs || used || gone;
            let mut spot = was.copied().filter(|_| held).unwrap_or(Spot {
                rank: Rank {
                    // One that ran before this rho-ui saw it was at rest then.
                    attention: if runs {
                        Attention::Rests
                    } else {
                        marks.rank.attention
                    },
                    ..marks.rank
                },
                working: false,
            });
            if row.pinned.is_some() {
                spot.working = false;
            } else if runs && !used && !spot.working {
                let left = self.due_in(families, ix, clock);
                spot.working = left.is_none();
                spots.moves_in = spots.moves_in.into_iter().chain(left).min();
            }
            spots.rows.insert(row.id.clone(), spot);
        }
        self.spots = spots;
    }

    /// How long until the work of the family of row `top` has gone on long
    /// enough to move it; `None` once it has. Only a turn says when it
    /// began: what else goes on, such as background work, moves it at once.
    fn due_in(&self, families: &Families, top: usize, clock: TurnInstant) -> Option<Duration> {
        iter::once(&top)
            .chain(families.members(top))
            .map(|&ix| self.rows[ix].activity)
            .filter(|activity| !activity.is_idle())
            .map(|activity| match activity {
                Activity::Working(Some(since)) => {
                    MOVES_AFTER.saturating_sub(clock.saturating_duration_since(since))
                }
                _ => Duration::ZERO,
            })
            .min()
            .filter(|left| !left.is_zero())
    }
}

/// Whether `row`, whose family comes to `marks`, works without the user. A
/// lead never leaves its section for it.
fn runs(row: &Row, marks: FamilyMarks) -> bool {
    marks.busy && marks.rank.attention >= Attention::Rests && row.kind != Kind::Lead
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::super::tests::{ended, here, id, job, mark, named, rebuild, saved, shown};
    use super::*;
    use crate::{
        session_list::{JobSession, SavedSession},
        Child, JobActivity, SessionMark,
    };

    /// "a", "b" and "c", last active in that order, "a" latest, at rest.
    fn list() -> SessionList {
        let mut list = SessionList::default();
        list.set_saved(
            &here(),
            [("a", 30), ("b", 20), ("c", 10)]
                .map(|(name, updated)| saved(name, Some(name), updated))
                .into(),
        );
        rebuild(&mut list, 40);
        list
    }

    fn act(list: &mut SessionList, text: &str, activity: Activity) {
        let mut rows = list.rows.iter_mut();
        rows.find(|row| row.id == id(text))
            .expect("listed")
            .activity = activity;
        rebuild(list, 40);
    }

    /// `text` works, for `ran` seconds by now.
    fn works(list: &mut SessionList, text: &str, ran: u64) {
        let since = TurnInstant::now().checked_sub(Duration::from_secs(ran));
        act(list, text, Activity::Working(since));
    }

    #[test]
    fn a_turn_moves_its_row_once_it_has_run_a_while() {
        let mut list = list();
        let began = TurnInstant::now();
        act(&mut list, "b", Activity::Working(Some(began)));
        act(&mut list, "c", Activity::Working(Some(began)));
        let mut at = |seconds| {
            let clock = began.checked_add(Duration::from_secs(seconds));
            let named = named(|_| ("atlas", Path::new("/w")));
            list.rebuild(40, clock.expect("in range"), &HashSet::new(), named);
            (shown(&list).join(" "), list.moves_in())
        };
        assert_eq!(at(5), ("a b c".to_owned(), Some(Duration::from_secs(15))));
        assert_eq!(at(20), ("a ~ [Working 2]".to_owned(), None));
    }

    #[test]
    fn work_that_goes_on_keeps_its_row_and_a_new_turn_starts_over() {
        let mut list = list();
        works(&mut list, "b", 21);
        // It goes on without a turn, and wakes for another.
        act(&mut list, "b", Activity::Background);
        works(&mut list, "b", 1);
        assert_eq!(shown(&list), ["a", "c", "~", "[Working 1]"]);
        act(&mut list, "b", Activity::Idle);
        assert_eq!(shown(&list), ["a", "b", "c"]);
        works(&mut list, "b", 1);
        assert_eq!(shown(&list), ["a", "b", "c"], "a new turn");
    }

    /// Its job alone tells of a session its daemon has yet to list, and the
    /// list that lands moves nothing.
    #[test]
    fn a_session_no_list_has_yet_goes_in_by_its_job() {
        let mut list = list();
        let jobs = [("old", 60), ("new", 1)];
        let jobs = jobs.map(|(name, ran)| JobSession {
            updated: 40,
            ..job(name, JobActivity::Working, Some(ran))
        });
        list.set_jobs(&here(), jobs.into(), TurnInstant::now(), 40);
        rebuild(&mut list, 40);
        assert_eq!(shown(&list).join(" "), "job new a b c ~ [Working 1]");

        let rows = [("a", 30), ("b", 20), ("new", 15), ("c", 10), ("old", 5)];
        let rows = rows.map(|(name, updated)| saved(name, Some(name), updated));
        list.set_saved(&here(), rows.into());
        rebuild(&mut list, 40);
        assert_eq!(shown(&list).join(" "), "new a b c ~ [Working 1]");
    }

    /// A turn's work changes its session's date, by which it would rise.
    #[test]
    fn a_row_at_work_keeps_its_order() {
        let mut list = list();
        works(&mut list, "c", 1);
        let worked = SavedSession {
            updated: 39,
            ..saved("c", Some("c"), 10)
        };
        let rest = [saved("a", Some("a"), 30), saved("b", Some("b"), 20)];
        list.set_saved(&here(), rest.into_iter().chain([worked]).collect());
        works(&mut list, "c", 1);
        assert_eq!(shown(&list), ["a", "b", "c"]);
        act(&mut list, "c", Activity::Idle);
        assert_eq!(shown(&list), ["c", "a", "b"], "it reports");
    }

    #[test]
    fn working_comes_back_as_the_user_left_it() {
        let mut list = list();
        works(&mut list, "b", 60);
        list.toggle(Part::Working);
        rebuild(&mut list, 40);
        assert_eq!(shown(&list), ["a", "c", "~", "[Working 1]", "b"]);
        act(&mut list, "b", Activity::Idle);
        works(&mut list, "c", 60);
        assert_eq!(shown(&list), ["a", "b", "~", "[Working 1]", "c"]);
        // A search holds it open.
        list.toggle(Part::Working);
        list.set_query("c");
        rebuild(&mut list, 40);
        assert_eq!(shown(&list), ["[Working 1]", "c"]);
    }

    #[test]
    fn the_session_on_screen_stays_where_it_was_opened() {
        let mut list = list();
        list.set_on_screen(Some(&id("b")));
        works(&mut list, "b", 60);
        assert_eq!(shown(&list), ["a", "b", "c"]);
        list.set_on_screen(Some(&id("a")));
        rebuild(&mut list, 40);
        assert_eq!(shown(&list), ["a", "c", "~", "[Working 1]"]);

        // Opened inside, it shows there though the part is closed, and
        // after its turn ends, until another is opened.
        list.set_on_screen(Some(&id("b")));
        act(&mut list, "b", Activity::Idle);
        assert_eq!(shown(&list), ["a", "c", "~", "[Working 1]", "b"]);
        list.set_on_screen(None);
        rebuild(&mut list, 40);
        assert_eq!(shown(&list), ["a", "b", "c"]);
    }

    /// Its daemon's end says nothing of what runs there. "b" was snoozed,
    /// which its work alone kept from its shelf.
    #[test]
    fn a_machine_that_went_away_keeps_its_rows_in_place_until_it_answers() {
        let mut list = list();
        mark(&mut list, "b", SessionMark::Snoozed { until: 90 });
        works(&mut list, "b", 60);
        works(&mut list, "c", 1);
        list.jobs_lost(&here(), TurnInstant::now(), 40);
        rebuild(&mut list, 40);
        assert_eq!(shown(&list), ["a", "c", "~", "[Working 1]"]);
        // Without its background work, its last turn reads as Done.
        list.set_last_turns(&here(), ended(&["b"]));
        rebuild(&mut list, 40);
        assert_eq!(shown(&list), ["a", "c", "~", "[Working 1]"]);
        // What is known to need the user shows, whoever says so.
        act(&mut list, "b", Activity::Waiting(None));
        assert_eq!(shown(&list), ["b", "a", "c"]);
        act(&mut list, "b", Activity::Idle);
        list.set_last_turns(&here(), HashMap::new());
        list.set_jobs(&here(), Vec::new(), TurnInstant::now(), 40);
        rebuild(&mut list, 40);
        assert_eq!(shown(&list), ["c", "a", "~", "[Snoozed 1]"]);
    }

    /// A menu or a rename would end with its row's move.
    #[test]
    fn a_row_the_user_acts_on_stays_until_they_are_done() {
        let mut list = list();
        list.set_in_use([id("b")].into());
        works(&mut list, "b", 60);
        assert_eq!(shown(&list), ["a", "b", "c"]);
        list.set_in_use(HashSet::new());
        rebuild(&mut list, 40);
        assert_eq!(shown(&list), ["a", "c", "~", "[Working 1]"]);
        // A title that failed to save has its box again, which shows though
        // the part is closed.
        list.set_in_use([id("b")].into());
        rebuild(&mut list, 40);
        assert_eq!(shown(&list), ["a", "c", "~", "[Working 1]", "b"]);
    }

    #[test]
    fn only_what_needs_nothing_of_the_user_goes_in() {
        let mut list = list();
        for name in ["a", "b", "c"] {
            works(&mut list, name, 60);
        }
        act(&mut list, "b", Activity::Waiting(None));
        assert_eq!(shown(&list), ["b", "~", "[Working 2]"], "needs you");
        act(&mut list, "a", Activity::Idle);
        act(&mut list, "b", Activity::Idle);
        list.set_last_turns(&here(), ended(&["b"]));
        rebuild(&mut list, 40);
        assert_eq!(shown(&list), ["b", "a", "~", "[Working 1]"], "done first");
        mark(&mut list, "c", SessionMark::Pinned { at: 40 });
        rebuild(&mut list, 40);
        assert_eq!(shown(&list), ["c", "b", "a"], "pinned");
    }

    /// A session under another works with it, and a lead's stays with the
    /// lead, which has its own spot.
    #[test]
    fn a_family_goes_in_as_one_and_a_lead_never() {
        for (kind, parts) in [
            (Kind::Session, "a b c ~ [Working 1]"),
            (Kind::Lead, "[Leads] top [Sessions] a b c"),
        ] {
            let mut list = list();
            let top = SavedSession {
                kind,
                ..saved("top", Some("top"), 5)
            };
            let child = SavedSession {
                parent: Some(id("top")),
                ..saved("child", Some("child"), 5)
            };
            let rest = [("a", 30), ("b", 20), ("c", 10)]
                .map(|(name, updated)| saved(name, Some(name), updated));
            list.set_saved(&here(), rest.into_iter().chain([top, child]).collect());
            works(&mut list, "child", 60);
            assert_eq!(shown(&list).join(" "), parts);
        }
    }

    /// A turn a client prompted in a finished subagent's session moves its
    /// parent as any work under it does. Without the parent, the subagent's
    /// own row, which no saved list dates, stays in the active list.
    #[test]
    fn a_subagents_own_turn_moves_its_parent_but_not_its_own_row() {
        for (parent, runs, asks, over) in [
            ("a", "b c ~ [Working 1]", "a b c", "a b c"),
            ("gone", "a b c job sub", "job sub a b c", "a b c"),
        ] {
            let mut list = list();
            let mut child = Child::subagent("explorer");
            child.own_turn = true;
            list.set_children(&here(), HashMap::from([(id("sub"), child)]));
            let mut at = |activity: Option<JobActivity>| {
                let jobs = activity.map(|activity| JobSession {
                    parent: Some(id(parent)),
                    ..job("sub", activity, Some(60))
                });
                let jobs = jobs.into_iter().collect();
                list.set_jobs(&here(), jobs, TurnInstant::now(), 40);
                rebuild(&mut list, 40);
                shown(&list).join(" ")
            };
            assert_eq!(at(Some(JobActivity::Working)), runs, "under {parent}");
            assert_eq!(at(Some(JobActivity::Waiting)), asks, "under {parent}");
            assert_eq!(at(None), over, "under {parent}");
        }
    }
}
