//! Where an entry or a turn is, and what element IDs call it.

use std::{collections::BTreeSet, fmt, ops::Range};

/// An entry's or a turn's index. Written out, as in an element's ID, it
/// counts from the one that was first before any page came, and down from there
/// for older history: a page of that moves the index but not the name. GPUI
/// keeps what an element holds, such as how far it is scrolled, by its ID and
/// those around it, so none of them may change under the user.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Ix {
    /// The index now.
    pub(crate) now: usize,
    /// How many older ones came since.
    paged: usize,
}

impl Ix {
    /// The one at `now` before any older history came.
    #[cfg(test)]
    pub(crate) fn first(now: usize) -> Self {
        Self { now, paged: 0 }
    }

    /// The one `n` after it.
    pub(crate) fn plus(self, n: usize) -> Self {
        Self {
            now: self.now + n,
            ..self
        }
    }
}

impl fmt::Display for Ix {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.now.checked_sub(self.paged) {
            Some(after) => write!(f, "{after}"),
            None => write!(f, "-{}", self.paged - self.now),
        }
    }
}

/// Names the transcript's entries, turns and runs of work, as [`Ix`] says.
#[derive(Default)]
pub(super) struct Names {
    /// How many entries of older history came.
    entries: usize,
    /// How many turns they added.
    turns: usize,
    /// The entry that was first as each page came, by its index now.
    firsts: BTreeSet<usize>,
}

impl Names {
    pub(super) fn entry(&self, now: usize) -> Ix {
        Ix {
            now,
            paged: self.entries,
        }
    }

    /// Where the entry that was named `ix` is now, for what kept the name
    /// while pages came, as an open menu does.
    pub(super) fn now(&self, ix: Ix) -> Option<usize> {
        (ix.now + self.entries).checked_sub(ix.paged)
    }

    pub(super) fn turn(&self, now: usize) -> Ix {
        Ix {
            now,
            paged: self.turns,
        }
    }

    /// The `run` of work of these entries: named by its first one before any
    /// page joined it.
    pub(super) fn run(&self, run: &Range<usize>) -> Ix {
        let first = self.firsts.range(run.clone()).next_back();
        self.entry(first.copied().unwrap_or(run.start))
    }

    /// A page of `entries` older ones came, which added `turns`.
    pub(super) fn prepend(&mut self, entries: usize, turns: usize) {
        self.entries += entries;
        self.turns += turns;
        self.firsts = self.firsts.iter().map(|first| first + entries).collect();
        self.firsts.insert(entries);
    }

    /// The entries from `from` on went.
    pub(super) fn truncate(&mut self, from: usize) {
        self.firsts.retain(|&first| first < from);
    }
}

#[cfg(test)]
mod tests {
    use super::Names;

    /// A run of work that two pages join keeps its name, and so do an entry
    /// and a turn; what a page brought is named below them. A name from before
    /// a page still finds its entry.
    #[test]
    fn pages_change_no_name() {
        let mut names = Names::default();
        assert_eq!(names.run(&(0..2)).to_string(), "0");
        let kept = names.entry(1);
        names.prepend(5, 1);
        names.prepend(3, 0);
        // Its first entry came with the second page.
        assert_eq!(names.run(&(2..10)).to_string(), "0");
        assert_eq!(names.entry(9).to_string(), "1");
        assert_eq!(names.now(kept), Some(9));
        assert_eq!(names.turn(1).to_string(), "0");
        assert_eq!(names.run(&(0..2)).to_string(), "-8");
        // Its first entry from before went, and one of the first page's is
        // what it is known by.
        names.truncate(8);
        assert_eq!(names.run(&(2..8)).to_string(), "-5");
    }
}
