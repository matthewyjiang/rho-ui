//! Phones store every picture as the sensor sees it, and say in the track's
//! header how to turn it upright.

/// How a shown pixel finds its stored one: all right angles and mirrorings.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) struct Turn {
    /// Rows are shown as columns.
    pub sideways: bool,
    /// What is stored at the right is shown first.
    pub from_right: bool,
    /// What is stored at the bottom is shown first.
    pub from_bottom: bool,
}

impl Turn {
    /// From a track header's matrix. Pictures that it scales or skews are
    /// shown as stored, like Chromium does.
    pub(super) fn parse(header: &[u8]) -> Self {
        const ONE: u32 = 1 << 16;
        // Version 1 has 64-bit times before it.
        let start = if header.first() == Some(&1) { 52 } else { 40 };
        let entry = |i: usize| {
            let bytes = header.get(start + 4 * i..)?.first_chunk()?;
            Some(i32::from_be_bytes(*bytes))
        };
        // The third of each row is for perspective.
        let (sideways, right, down) = match [0, 1, 3, 4].map(entry) {
            [Some(right), Some(0), Some(0), Some(down)] => (false, right, down),
            [Some(0), Some(right), Some(down), Some(0)] => (true, right, down),
            _ => return Self::default(),
        };
        if right.unsigned_abs() != ONE || down.unsigned_abs() != ONE {
            return Self::default();
        }
        Self {
            sideways,
            from_right: right < 0,
            from_bottom: down < 0,
        }
    }

    /// The size of a stored `width`×`height` picture as shown.
    pub(super) fn shown<T>(self, width: T, height: T) -> (T, T) {
        if self.sideways {
            (height, width)
        } else {
            (width, height)
        }
    }

    /// The stored column and row of the pixel shown at `x`, `y`.
    #[inline]
    pub(super) fn stored(self, x: usize, y: usize, width: usize, height: usize) -> (usize, usize) {
        let (column, row) = if self.sideways { (y, x) } else { (x, y) };
        (
            if self.from_right {
                width - 1 - column
            } else {
                column
            },
            if self.from_bottom {
                height - 1 - row
            } else {
                row
            },
        )
    }
}

/// Each matrix, and where it shows the corners of a stored 3×2 picture,
/// numbered by row: `a b / c d` maps a stored column and row to
/// `a·column + c·row` across and `b·column + d·row` down.
#[test]
fn turns_by_right_angles_and_mirrors() {
    let stored = [1, 2, 3, 4, 5, 6];
    for (matrix, expected) in [
        ([1, 0, 0, 1], [[1, 2, 3].as_slice(), &[4, 5, 6]].as_slice()),
        ([0, 1, -1, 0], &[&[4, 1], &[5, 2], &[6, 3]]), // Clockwise.
        ([-1, 0, 0, -1], &[&[6, 5, 4], &[3, 2, 1]]),
        ([0, -1, 1, 0], &[&[3, 6], &[2, 5], &[1, 4]]), // The other way.
        ([-1, 0, 0, 1], &[&[3, 2, 1], &[6, 5, 4]]),
        ([1, 0, 0, -1], &[&[4, 5, 6], &[1, 2, 3]]),
        ([0, 1, 1, 0], &[&[1, 4], &[2, 5], &[3, 6]]),
        ([0, -1, -1, 0], &[&[6, 3], &[5, 2], &[4, 1]]),
        // Twice as wide, skewed, and nothing at all: as stored.
        ([2, 0, 0, 1], &[&[1, 2, 3], &[4, 5, 6]]),
        ([-32_768, 0, 0, 1], &[&[1, 2, 3], &[4, 5, 6]]), // `i32::MIN`.
        ([1, 1, 0, 1], &[&[1, 2, 3], &[4, 5, 6]]),
        ([0, 0, 0, 0], &[&[1, 2, 3], &[4, 5, 6]]),
    ] {
        for (version, start) in [(0, 40), (1, 52)] {
            let mut header = vec![0; start + 36];
            header[0] = version;
            for (value, i) in matrix.into_iter().zip([0_usize, 1, 3, 4]) {
                let value: i32 = value << 16;
                header[start + 4 * i..][..4].copy_from_slice(&value.to_be_bytes());
            }
            let turn = Turn::parse(&header);
            let (width, height) = turn.shown(3, 2);
            let shown: Vec<Vec<i32>> = (0..height)
                .map(|y| {
                    (0..width)
                        .map(|x| turn.stored(x, y, 3, 2))
                        .map(|(column, row)| stored[row * 3 + column])
                        .collect()
                })
                .collect();
            assert_eq!(shown, expected, "{matrix:?} in version {version}");
        }
    }
}
