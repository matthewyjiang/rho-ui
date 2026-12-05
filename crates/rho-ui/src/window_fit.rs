//! The sidebar and the right panel give way to the main pane in a window too
//! narrow for all three, so the pane keeps [`MIN_PANE_REMS`]. The panel
//! first shrinks to its narrowest ([`crate::right_panel`]). Then the sidebar
//! collapses to its rail, which keeps its buttons and its marks of the
//! sessions that wait or work, and only then does the panel hide, its
//! surface gone from view whole. Each layout takes the way that pushes out
//! least, so widening the window brings back what narrowing pushed out.
//!
//! The user's own choices win over the pane's room: what they collapsed
//! stays collapsed, and what they open in a window too narrow for it stays
//! open until the window narrows again, or until the window would keep it
//! open anyway, as when they close the other side.

use crate::motion::Pace;
use crate::right_panel::MIN_PANE_REMS;

/// What the user chose of a side, as the window sees it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Choice {
    /// Collapsed or hidden, which the window leaves so.
    Closed,
    /// Open, which the window may push out.
    Open,
    /// Opened since the window last narrowed, which the window keeps open.
    Held,
}

/// A side of the main pane, its widths in rems.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Side {
    /// Its width open, at the narrowest the window may make it.
    pub(crate) open: f32,
    /// Its width collapsed: the sidebar's rail, or nothing for the panel.
    pub(crate) collapsed: f32,
    pub(crate) choice: Choice,
}

impl Side {
    fn width(self, push: Push) -> f32 {
        match (self.choice, push) {
            (Choice::Closed, _) | (_, Push::Pushed) => self.collapsed,
            (Choice::Open | Choice::Held, Push::Kept) => self.open,
        }
    }

    /// The most the window may do to it.
    fn most(self) -> Push {
        match self.choice {
            Choice::Open => Push::Pushed,
            Choice::Closed | Choice::Held => Push::Kept,
        }
    }
}

/// What the window does to a side.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Push {
    /// Laid out as the user left it.
    #[default]
    Kept,
    /// Collapsed, though the user left it open.
    Pushed,
}

/// What the window does to each side.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Pushes {
    pub(crate) sidebar: Push,
    pub(crate) panel: Push,
}

/// What a row `row` rems wide does to `sidebar` and `panel`: the first of
/// pushing out nothing, the sidebar, the panel and both that leaves the main
/// pane its room, of what the window may do; the most it may when none does.
pub(crate) fn push(row: f32, sidebar: Side, panel: Side) -> Pushes {
    use Push::{Kept, Pushed};
    let most = Pushes {
        sidebar: sidebar.most(),
        panel: panel.most(),
    };
    [
        (Kept, Kept),
        (Pushed, Kept),
        (Kept, Pushed),
        (Pushed, Pushed),
    ]
    .into_iter()
    .map(|(sidebar, panel)| Pushes { sidebar, panel })
    .filter(|ways| ways.sidebar <= most.sidebar && ways.panel <= most.panel)
    .find(|ways| row - sidebar.width(ways.sidebar) - panel.width(ways.panel) >= MIN_PANE_REMS)
    .unwrap_or(most)
}

/// Which sides' holds keep nothing open: the window would keep those sides
/// open without them, so they can go, and the side the user opens next
/// wins the room.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Loose {
    pub(crate) sidebar: bool,
    pub(crate) panel: bool,
}

/// The holds of `sidebar` and `panel` in a row `row` rems wide that keep
/// nothing open.
pub(crate) fn loose(row: f32, sidebar: Side, panel: Side) -> Loose {
    let open = |side: Side| Side {
        choice: Choice::Open,
        ..side
    };
    Loose {
        sidebar: sidebar.choice == Choice::Held
            && push(row, open(sidebar), panel).sidebar == Push::Kept,
        panel: panel.choice == Choice::Held && push(row, sidebar, open(panel)).panel == Push::Kept,
    }
}

/// What the window does to a side, beside what the user chose of it, which
/// its layout keeps: never saved, so a side the window pushed out opens
/// again in the next run.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Squeeze {
    push: Push,
    /// Whether the user opened the side since the window last narrowed.
    held: bool,
    /// How the side's last opening or shutting plays.
    pace: Pace,
}

impl Squeeze {
    pub(crate) fn push(self) -> Push {
        self.push
    }

    /// How the side's last opening or shutting plays: a move the user made,
    /// or a jump the window made.
    pub(crate) fn pace(self) -> Pace {
        self.pace
    }

    /// The choice of a side the user left open.
    pub(crate) fn choice(self) -> Choice {
        if self.held {
            Choice::Held
        } else {
            Choice::Open
        }
    }

    /// Sets what the window does, which plays at `pace` if it changes the
    /// side; returns whether it did.
    pub(crate) fn set(&mut self, push: Push, pace: Pace) -> bool {
        let changed = self.push != push;
        self.push = push;
        if changed {
            self.pace = pace;
        }
        changed
    }

    /// The window narrowed, and may push the side out again; returns whether
    /// it was held.
    pub(crate) fn release(&mut self) -> bool {
        std::mem::take(&mut self.held)
    }

    /// The user opened the side: shown, and held against a narrow window.
    pub(crate) fn opened(&mut self) {
        *self = Self {
            push: Push::Kept,
            held: true,
            pace: Pace::Moves,
        };
    }

    /// The user closed the side, which moves shut.
    pub(crate) fn closed(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use super::{loose, push, Choice, Loose, Push, Pushes, Side};

    /// The sidebar, `choice`, at `open` rems, with its 3 rem rail.
    fn sidebar(open: f32, choice: Choice) -> Side {
        Side {
            open,
            collapsed: 3.,
            choice,
        }
    }

    /// The panel, `choice`, at its 16 rem narrowest.
    fn panel(choice: Choice) -> Side {
        Side {
            open: 16.,
            collapsed: 0.,
            choice,
        }
    }

    /// The sidebar goes to its rail before the panel hides; the panel alone
    /// goes when that is enough; what the user collapsed stays so, and what
    /// they hold open stays open, though the pane is short.
    #[test]
    fn the_sides_give_way_in_order() {
        use Choice::{Closed, Held, Open};
        use Push::{Kept, Pushed};
        // (row, sidebar, panel) -> (sidebar, panel); 1 rem is 16px.
        let cases = [
            (75., sidebar(18., Open), panel(Open), (Kept, Kept)),
            (56.25, sidebar(18., Open), panel(Open), (Pushed, Kept)),
            (45., sidebar(18., Open), panel(Open), (Pushed, Pushed)),
            (46.875, sidebar(14., Open), panel(Open), (Kept, Pushed)),
            (45., sidebar(18., Closed), panel(Open), (Kept, Pushed)),
            (45., sidebar(18., Open), panel(Held), (Pushed, Kept)),
        ];
        for (row, sidebar, panel, (s, p)) in cases {
            let expected = Pushes {
                sidebar: s,
                panel: p,
            };
            assert_eq!(push(row, sidebar, panel), expected, "{row} {sidebar:?}");
        }
    }

    /// A hold goes once the window would keep its side open without it, so
    /// the side opened next wins: a held sidebar beside a hidden panel, but
    /// not one the panel would push out, nor one in a window too narrow.
    #[test]
    fn a_hold_goes_once_it_keeps_nothing_open() {
        use Choice::{Closed, Held, Open};
        // (row, sidebar, panel) -> (sidebar's hold goes, panel's hold goes).
        let cases = [
            (56.25, sidebar(18., Held), panel(Closed), (true, false)),
            (56.25, sidebar(18., Held), panel(Open), (false, false)),
            (56.25, sidebar(18., Held), panel(Held), (false, false)),
            (75., sidebar(18., Held), panel(Held), (true, true)),
        ];
        for (row, sidebar, panel, (s, p)) in cases {
            let expected = Loose {
                sidebar: s,
                panel: p,
            };
            assert_eq!(loose(row, sidebar, panel), expected, "{row} {sidebar:?}");
        }
    }
}
