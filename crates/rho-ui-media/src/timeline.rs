//! When each picture is shown. A file stores its pictures in the order they
//! are decoded: with B-frames, after an edit or at a variable frame rate that
//! is not simply one after the other.
use crate::Error::{self, Invalid};
use crate::Refusal;
use std::ops::Range;

/// One packet's picture on the track's own clock, zero at the edit's start.
#[derive(Clone, Copy, Debug)]
pub(super) struct Picture {
    pub time: i64,
    pub duration: i64,
}

/// The length of the edit, on the movie's clock.
#[derive(Clone, Copy, Debug)]
pub(super) struct Edit {
    pub length: i64,
    /// Ticks per second.
    pub scale: i64,
}

/// Where every picture goes, on the 48 kHz clock.
#[derive(Debug)]
pub(super) struct Timeline {
    /// When each shown picture starts. The first is at zero, and they rise.
    pub starts: Vec<usize>,
    /// The end of the last one.
    pub end: usize,
    /// By packet: its picture's place in the order of all their times. The
    /// parser keeps only those of the packets it has decoded.
    pub places: Vec<usize>,
    /// By place: the picture's index in `starts`, or [`HIDDEN`].
    pub slots: Vec<usize>,
}

/// The most pictures that wait for an earlier one: H.264's own limit. More of
/// them would let a file fill the memory.
pub(super) const REORDERED: usize = 16;

/// A picture that is only decoded, as others need it.
pub(super) const HIDDEN: usize = usize::MAX;

impl Timeline {
    /// `scale` is the track's ticks per second. Without an edit, all is shown.
    pub(super) fn new(pictures: &[Picture], scale: i64, edit: Option<Edit>) -> Result<Self, Error> {
        let at = |time: i64, scale: i64, rate: i64| {
            let ticks = time.checked_mul(rate).ok_or(Invalid)?;
            ticks.checked_div(scale).ok_or(Invalid)
        };
        let sample = |time: i64, scale: i64| {
            usize::try_from(at(time.max(0), scale, 48_000)?).map_err(|_| Invalid)
        };
        let mut last = 0;
        for picture in pictures {
            last = last.max(picture.time.checked_add(picture.duration).ok_or(Invalid)?);
        }
        // An edit has whole movie ticks: libavformat writes 4,167 ms for 100
        // pictures at 24 fps. Only one shorter than that cuts the end off.
        let end = match edit {
            Some(edit) if edit.length < at(last, scale, edit.scale)? => {
                sample(edit.length, edit.scale)?
            }
            _ => sample(last, scale)?,
        };
        let mut order: Vec<usize> = (0..pictures.len()).collect();
        order.sort_by_key(|&packet| (pictures[packet].time, packet));
        let mut places = vec![0; pictures.len()];
        let mut slots = vec![HIDDEN; pictures.len()];
        let mut starts: Vec<usize> = Vec::with_capacity(pictures.len());
        for (place, &packet) in order.iter().enumerate() {
            places[packet] = place;
            let start = sample(pictures[packet].time, scale)?;
            if start >= end {
                continue;
            }
            // Only the last of several pictures at one instant is seen. That
            // is also how those before the edit give way to its first.
            if starts.last() == Some(&start) {
                slots[place - 1] = HIDDEN;
            } else {
                starts.push(start);
            }
            slots[place] = starts.len() - 1;
        }
        let mut here = vec![false; places.len()];
        let mut turn = 0;
        for (before, &place) in places.iter().enumerate() {
            here[place] = true;
            while here.get(turn) == Some(&true) {
                turn += 1;
            }
            if before + 1 - turn > REORDERED {
                return Err(Refusal::Layout.into());
            }
        }
        // One that starts late is shown from the beginning.
        *starts.first_mut().ok_or(Invalid)? = 0;
        Ok(Self {
            starts,
            end,
            places,
            slots,
        })
    }

    /// The packets that hold every shown picture.
    pub(super) fn shown(&self) -> Range<usize> {
        let shown = |&place: &usize| self.slots[place] != HIDDEN;
        let first = self.places.iter().position(shown).unwrap_or_default();
        let last = self.places.iter().rposition(shown).unwrap_or_default();
        first..last + 1
    }
}

/// Reordered, uneven, repeated, early and late times. A picture in the wrong
/// place, or a hidden one that is shown, breaks playback without an error.
#[test]
fn places_every_picture_at_its_own_time() {
    const H: usize = HIDDEN;
    // All clocks have 48 ticks a second, so 1,000 samples each. Pictures by
    // packet (time, duration) and the edit's length; then the starts, the
    // end, each packet's frame and the packets that are needed.
    type Case<'a> = (
        &'a [(i64, i64)],
        i64,
        &'a [usize],
        usize,
        &'a [usize],
        Range<usize>,
    );
    const REORDERED: &[(i64, i64)] = &[(0, 3), (9, 4), (3, 1), (4, 5)];
    const EARLY: &[(i64, i64)] = &[(-9, 4), (-5, 4), (-1, 4), (3, 4)];
    const EQUAL: &[(i64, i64)] = &[(0, 2), (4, 2), (2, 2), (2, 2), (2, 2)];
    let timeline = |times: &[(i64, i64)], length| {
        let picture = |&(time, duration): &(i64, i64)| Picture { time, duration };
        let pictures: Vec<_> = times.iter().map(picture).collect();
        Timeline::new(&pictures, 48, Some(Edit { length, scale: 48 }))
    };
    let cases: [Case<'_>; 5] = [
        // An edit can't extend the last picture.
        (
            REORDERED,
            99,
            &[0, 3000, 4000, 9000],
            13_000,
            &[0, 3, 1, 2],
            0..4,
        ),
        // It ends before the last one, which the others still need.
        (REORDERED, 8, &[0, 3000, 4000], 8000, &[0, H, 1, 2], 0..4),
        // It starts inside the third picture, which it then shows.
        (EARLY, 99, &[0, 3000], 7000, &[H, H, 0, 1], 2..4),
        // At equal times the later packet wins.
        (EQUAL, 99, &[0, 2000, 4000], 6000, &[0, 2, H, H, 1], 0..5),
        // The first picture is late: it is shown from the beginning.
        (&[(5, 1), (6, 1)], 99, &[0, 6000], 7000, &[0, 1], 0..2),
    ];
    for (times, length, starts, end, frames, needed) in cases {
        let t = timeline(times, length).unwrap();
        let slots: Vec<_> = t.places.iter().map(|&place| t.slots[place]).collect();
        let shown = t.shown();
        assert_eq!(
            (&t.starts[..], t.end, &slots[..], shown),
            (starts, end, frames, needed)
        );
    }
    // Stored back to front, all wait for the last.
    let back = |count| (0..count).rev().map(|time| (time, 1)).collect::<Vec<_>>();
    assert!(timeline(&back(17), 99).is_ok());
    let error = timeline(&back(18), 99).err();
    assert_eq!(error, Some(Refusal::Layout.into()));
    // Nothing to see, or more than the clock can count.
    for (time, duration, length) in [
        (-5, 5, 99),
        (0, 0, 99),
        (0, 1, 0),
        (i64::MAX, 1, 99),
        (i64::MAX / 2, 1, 99),
    ] {
        let error = timeline(&[(time, duration)], length).err();
        assert_eq!(error, Some(Invalid), "{time} + {duration}");
    }
}
