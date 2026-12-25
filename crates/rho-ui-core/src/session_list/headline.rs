//! What a row says of its state in a word: its session's own and that of
//! the sessions under it as one, whichever presses most.

use std::{iter, sync::Arc};

use crate::{Kind, SessionKey};

use super::{shelf::Shelf, Row, SessionList, Status};

/// The one thing a row says of its state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Headline {
    /// This many sessions wait for the user, under it or itself among them.
    Asks(usize),
    /// Its session's own status, or that of what goes on under it, without
    /// its clock, which the card has.
    Is(Status),
    /// Nothing: its age stands there.
    Rests,
}

impl Headline {
    /// The status whose icon and color it has.
    pub fn status(self) -> Option<Status> {
        match self {
            Headline::Asks(_) => Some(Status::NeedsYou(None)),
            Headline::Is(status) => Some(status),
            Headline::Rests => None,
        }
    }

    /// How it reads: "2 need you", else its status's word.
    pub fn word(self) -> Option<Arc<str>> {
        match self {
            Headline::Asks(1) => Some("1 needs you".into()),
            Headline::Asks(count) => Some(format!("{count} need you").into()),
            Headline::Is(status) => Some(status.word()),
            Headline::Rests => None,
        }
    }
}

/// What the sessions under a row come to.
#[derive(Default)]
struct Under {
    waiting: usize,
    lost: bool,
    working: bool,
}

impl SessionList {
    /// What `row` says of its state. A shelved row speaks for its own
    /// session alone.
    pub fn headline(&self, row: &Row) -> Headline {
        let own = row.status();
        if row.shelf != Shelf::Active {
            return own.map_or(Headline::Rests, Headline::Is);
        }
        let under = self.under(row);
        let asks = matches!(own, Some(Status::NeedsYou(_)));
        if under.waiting > 0 {
            return Headline::Asks(under.waiting + usize::from(asks));
        }
        if asks {
            return Headline::Is(Status::NeedsYou(None));
        }
        if under.lost || own == Some(Status::CantRestore) {
            return Headline::Is(Status::CantRestore);
        }
        if own == Some(Status::Failed) || self.failed_for_user(row) > 0 {
            return Headline::Is(Status::Failed);
        }
        match own {
            Some(Status::Working(_)) => Headline::Is(Status::Working(None)),
            Some(status) => Headline::Is(status),
            None if under.working => Headline::Is(Status::Working(None)),
            None => Headline::Rests,
        }
    }

    fn under(&self, row: &Row) -> Under {
        if row.kind == Kind::Lead {
            return self.lead_ix(&row.id).map_or_default(|ix| {
                let summary = self.lead_summary(ix, |_| None);
                Under {
                    waiting: summary.waiting,
                    lost: summary.lost > 0,
                    working: summary.working > 0,
                }
            });
        }
        self.agent_counts(&row.id).map_or_default(|counts| Under {
            waiting: counts.waiting,
            lost: false,
            working: counts.working > 0,
        })
    }

    /// Lead `id`'s index into the rows, while the active list shows it.
    pub fn lead_ix(&self, id: &SessionKey) -> Option<usize> {
        let mut shown = self.lead_trees.keys().copied();
        shown.find(|&ix| self.rows[ix].id == *id)
    }

    /// How many sessions under `row` failed on a turn the user prompted.
    pub fn failed_for_user(&self, row: &Row) -> usize {
        let Some(ix) = self.lead_ix(&row.id) else {
            let agents = self.agents.get(&row.id);
            return agents.map_or(0, |agents| agents.failed_for_user);
        };
        self.lead_streams(ix)
            .iter()
            .flat_map(|stream| iter::once(&stream.row).chain(&stream.workers))
            .filter(|&&ix| self.rows[ix].failed_for_user())
            .count()
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;
    use crate::{
        session_list::{
            tests::{here, id, job, rebuild, saved},
            SavedSession,
        },
        JobActivity, LastTurn, PromptedBy, SessionMark, SessionSeen, TurnInstant,
    };

    /// A turn that failed at 5, which `by` prompted and a person saw at
    /// `seen`.
    fn failed(by: PromptedBy, seen: Option<u64>) -> LastTurn {
        LastTurn {
            seen: SessionSeen::new(Some(5), seen),
            failed: true,
            prompted_by: Some(by),
        }
    }

    /// A row says the one thing that presses most, of its own session and
    /// of those under it: how many wait for the user, a failed turn nobody
    /// else handles, then work. A lead's row and a plain session's follow
    /// the same rule.
    #[test]
    fn a_row_says_what_presses_most() {
        use Headline::{Asks, Is, Rests};
        use JobActivity::{Background, Waiting, Working};
        use PromptedBy::{Agent, Person};
        type Case<'a> = (
            &'a [(&'a str, JobActivity)],
            &'a [(&'a str, LastTurn)],
            Headline,
        );
        let table: [Case<'_>; 12] = [
            (&[], &[], Rests),
            (&[("w1", Working)], &[], Is(Status::Working(None))),
            (&[("top", Waiting)], &[], Is(Status::NeedsYou(None))),
            (&[("top", Working), ("w1", Waiting)], &[], Asks(1)),
            (&[("top", Waiting), ("w1", Waiting)], &[], Asks(2)),
            (&[("top", Background)], &[], Is(Status::Background)),
            // The starter reads what its own prompts came to.
            (&[], &[("w1", failed(Agent, None))], Rests),
            (&[], &[("w1", failed(Person, None))], Is(Status::Failed)),
            (&[], &[("w1", failed(Person, Some(6)))], Rests),
            (&[], &[("top", failed(Person, None))], Is(Status::Failed)),
            // A failure outlasts the others' work, not a request.
            (
                &[("w2", Working)],
                &[("w1", failed(Person, None))],
                Is(Status::Failed),
            ),
            (&[("w2", Waiting)], &[("w1", failed(Person, None))], Asks(1)),
        ];
        for kind in [Kind::Session, Kind::Lead] {
            for (ix, (jobs, turns, says)) in table.into_iter().enumerate() {
                let mut list = SessionList::default();
                let top = SavedSession {
                    kind,
                    ..saved("top", Some("Top"), 3)
                };
                let worker = |text| SavedSession {
                    parent: Some(id("top")),
                    ..saved(text, Some(text), 2)
                };
                list.set_saved(&here(), vec![top, worker("w1"), worker("w2")]);
                let turns: HashMap<_, _> =
                    (turns.iter().map(|&(text, turn)| (id(text), turn))).collect();
                list.set_last_turns(&here(), turns);
                let jobs = jobs.iter().map(|&(text, does)| job(text, does, None));
                list.set_jobs(&here(), jobs.collect(), TurnInstant::now(), 10);
                rebuild(&mut list, 10);
                let row = list.row(&id("top")).expect("the row");
                assert_eq!(list.headline(row), says, "{kind:?}, case {ix}");
            }
        }
    }

    /// A session put away on its own asks nothing of the user, so its
    /// failure isn't its starter's to say.
    #[test]
    fn a_failure_put_away_is_not_said() {
        let mut list = SessionList::default();
        let child = SavedSession {
            parent: Some(id("top")),
            mark: Some(SessionMark::Snoozed { until: 100 }),
            ..saved("w1", Some("w1"), 2)
        };
        list.set_saved(&here(), vec![saved("top", Some("Top"), 3), child]);
        let turn = failed(PromptedBy::Person, None);
        list.set_last_turns(&here(), HashMap::from([(id("w1"), turn)]));
        rebuild(&mut list, 10);
        let row = list.row(&id("top")).expect("the row");
        assert_eq!(list.headline(row), Headline::Rests);
    }
}
