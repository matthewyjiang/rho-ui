//! Where a line of a text went when the text was read again, for a surface
//! that keeps the reader's place ([`super::diff`], [`super::files`]).

use std::{collections::HashMap, hash::Hash};

/// Where [`follow`] found a line, or [`follow_offset`] an offset, from 0 in
/// the new text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Followed {
    /// The line itself.
    Same(usize),
    /// The line is gone: the one that stands in its place, if as many lines
    /// do as stood there before, or else the nearest line left.
    Near(usize),
}

impl Followed {
    pub(super) fn at(self) -> usize {
        match self {
            Self::Same(at) | Self::Near(at) => at,
        }
    }

    /// Where the line itself is, if it is still there.
    pub(super) fn same(self) -> Option<usize> {
        match self {
            Self::Same(at) => Some(at),
            Self::Near(_) => None,
        }
    }
}

/// Where line `at` of `old` is in `new`, or `None` if either has no such
/// place. The lines both texts start and end with match, and between them
/// those that each text has once; `at` is placed by the nearest of these on
/// either side. It takes one pass over each text, so the UI thread can
/// follow a line of the longest file a surface opens, where a full diff of
/// one rewritten throughout could take seconds.
pub(super) fn follow<L: Copy + Eq + Hash>(old: &[L], new: &[L], at: usize) -> Option<Followed> {
    let line = *old.get(at)?;
    let last = new.len().checked_sub(1)?;
    let pairs = old.iter().zip(new);
    let head = pairs.take_while(|(old, new)| old == new).count();
    let pairs = old[head..].iter().rev().zip(new[head..].iter().rev());
    let tail = pairs.take_while(|(old, new)| old == new).count();
    let (old_end, new_end) = (old.len() - tail, new.len() - tail);
    if at < head {
        return Some(Followed::Same(at));
    }
    if at >= old_end {
        return Some(Followed::Same(new_end + (at - old_end)));
    }

    // How often each line comes in the changed part of each text, and where
    // it last did in the new one.
    let mut seen: HashMap<L, (usize, usize, usize)> = HashMap::new();
    for line in &old[head..old_end] {
        seen.entry(*line).or_default().0 += 1;
    }
    for (ix, line) in new.iter().enumerate().take(new_end).skip(head) {
        if let Some((_, count, place)) = seen.get_mut(line) {
            *count += 1;
            *place = ix;
        }
    }
    let matched = |ix: usize| match seen.get(&old[ix]) {
        Some(&(1, 1, place)) => Some(place),
        _ => None,
    };
    if let Some(place) = matched(at) {
        return Some(Followed::Same(place));
    }
    // The first line past the match before `at`, and the match after it.
    let (old_from, new_from) = (head..at)
        .rev()
        .find_map(|ix| Some((ix + 1, matched(ix)? + 1)))
        .unwrap_or((head, head));
    let (old_to, new_to) = (at + 1..old_end)
        .find_map(|ix| Some((ix, matched(ix)?)))
        .unwrap_or((old_end, new_end));
    let down = new_from + (at - old_from);
    let up = new_to.checked_sub(old_to - at);
    let same = [Some(down), up]
        .into_iter()
        .flatten()
        .find(|&ix| new.get(ix) == Some(&line));
    if let Some(ix) = same {
        return Some(Followed::Same(ix));
    }
    let left_before = new_from.checked_sub(1);
    let left_after = (new_to <= last).then_some(new_to);
    let near = match (left_before, left_after) {
        _ if new_to.checked_sub(new_from) == Some(old_to - old_from) => down,
        (Some(before), Some(after)) => {
            if at + 1 - old_from < old_to - at {
                before
            } else {
                after
            }
        }
        (Some(left), None) | (None, Some(left)) => left,
        (None, None) => down.min(last),
    };
    Some(Followed::Near(near))
}

/// Where byte `offset` of `old` is in `new`: as far into its line, or at the
/// start of the line [`follow`] gives instead.
pub(super) fn follow_offset(old: &str, new: &str, offset: usize) -> Option<Followed> {
    let before = &old[..offset];
    let line = before.matches('\n').count();
    let column = offset - before.rfind('\n').map_or(0, |at| at + 1);
    let old: Vec<&str> = old.split('\n').collect();
    let new: Vec<&str> = new.split('\n').collect();
    let went = follow(&old, &new, line)?;
    let start: usize = new[..went.at()].iter().map(|line| line.len() + 1).sum();
    Some(match went {
        Followed::Same(_) => Followed::Same(start + column),
        Followed::Near(_) => Followed::Near(start),
    })
}

#[cfg(test)]
mod tests {
    use super::{follow, Followed::*};

    /// A line is followed through edits around it, even one the text
    /// repeats; one that is gone gives way to what took its place.
    #[test]
    fn a_line_is_followed_through_edits() {
        let old = ["a", "}", "b", "}", "c", "}", "d"];
        let cases: [(&str, &[&str], usize, _); 10] = [
            ("unchanged", &old, 3, Some(Same(3))),
            (
                "added above",
                &["new", "a", "}", "b", "}", "c", "}", "d"],
                3,
                Some(Same(4)),
            ),
            (
                "edits on both sides",
                &["x", "a", "}", "b", "}", "c", "}", "d", "y"],
                4,
                Some(Same(5)),
            ),
            (
                "a repeated line, by the line after it",
                &["x", "b", "new", "}", "c", "}", "y"],
                3,
                Some(Same(3)),
            ),
            (
                "rewritten in place",
                &["a", "}", "b", "}", "C", "}", "d"],
                4,
                Some(Near(4)),
            ),
            (
                "cut nearer the line before, as others came elsewhere",
                &["a", "x", "y", "z", "w", "v", "u", "d"],
                1,
                Some(Near(0)),
            ),
            ("cut with those around it", &["a", "d"], 3, Some(Near(1))),
            ("cut at the end", &["a", "}", "b"], 6, Some(Near(2))),
            ("all gone", &[], 3, None),
            ("nothing in common", &["x", "y"], 6, Some(Near(1))),
        ];
        for (what, new, at, want) in cases {
            assert_eq!(follow(&old, new, at), want, "{what}");
        }
    }
}
