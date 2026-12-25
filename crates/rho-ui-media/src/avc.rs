//! What an H.264 stream says of itself. Checked here, the same on every
//! system, before a decoder allocates for it.
use crate::colors::Range;
use crate::{Colors, Error, Refusal};
use Error::Invalid;
type Result<T> = std::result::Result<T, Error>;

/// H.264 allows no more reference pictures than this at any level.
const MAX_REFERENCES: u32 = 16;

/// The decoder's setup data and its one sequence and picture parameter set.
pub(super) struct Avc<'a> {
    pub record: &'a [u8],
    pub sps: &'a [u8],
    pub pps: &'a [u8],
    pub colors: Colors,
}

/// A NAL unit's type. H.264 allows no start code in one, nor its top bit set.
/// Decoders that look for either would find parameter sets we didn't check.
fn kind(nal: &[u8]) -> Result<u8> {
    let &head = nal.first().ok_or(Invalid)?;
    if head > 127 || nal.windows(3).any(|bytes| bytes == [0, 0, 1]) {
        return Err(Invalid);
    }
    Ok(head & 31)
}

fn parameter(bytes: &[u8], wanted: u8) -> Result<(&[u8], &[u8])> {
    let (size, bytes) = bytes.split_first_chunk::<2>().ok_or(Invalid)?;
    let (set, rest) = bytes
        .split_at_checked(usize::from(u16::from_be_bytes(*size)))
        .ok_or(Invalid)?;
    if kind(set)? != wanted {
        return Err(Invalid);
    }
    Ok((set, rest))
}

impl<'a> Avc<'a> {
    /// An `avcC` record, for pictures of `width` by `height`.
    pub(super) fn parse(record: &'a [u8], width: u16, height: u16) -> Result<Self> {
        // Four-byte NAL lengths, one sequence and one picture parameter set.
        if !(8..=usize::from(u16::MAX)).contains(&record.len())
            || record[0] != 1
            || record[4] != 255
            || record[5] & 31 != 1
        {
            return Err(Refusal::Layout.into());
        }
        let (sps, rest) = parameter(&record[6..], 7)?;
        if rest.first() != Some(&1) {
            return Err(Refusal::Layout.into());
        }
        let (pps, _) = parameter(&rest[1..], 8)?;
        let mut bits = Bits::of(sps);
        if bits.visible_size()? != (width.into(), height.into()) {
            return Err(Invalid);
        }
        let colors = bits.colors(height.into())?;
        Ok(Self {
            record,
            sps,
            pps,
            colors,
        })
    }

    /// Refuses a `packet` with another parameter set than the one checked above,
    /// so that nothing changes midway. Else whether decoding can start at it.
    pub(super) fn check(&self, mut packet: &[u8]) -> Result<bool> {
        let mut key = false;
        while let Some((size, rest)) = packet.split_first_chunk::<4>() {
            let size = usize::try_from(u32::from_be_bytes(*size)).map_err(|_| Invalid)?;
            let (nal, rest) = rest.split_at_checked(size).ok_or(Invalid)?;
            match kind(nal)? {
                5 => key = true,
                7 if nal[1..] != self.sps[1..] => return Err(Refusal::Changes.into()),
                _ => {}
            }
            packet = rest;
        }
        Ok(key) // Decoders pass over a rest too short for a length.
    }
}

/// Reads a sequence parameter set (H.264, 7.3.2.1.1) bit by bit.
struct Bits {
    bytes: Vec<u8>,
    next: usize,
}

impl Bits {
    fn of(nal: &[u8]) -> Self {
        // A 3 after two zeros only keeps them from looking like a start code.
        let mut bytes = Vec::with_capacity(nal.len());
        let mut zeros = 0;
        for &byte in &nal[1..] {
            if zeros >= 2 && byte == 3 {
                zeros = 0;
                continue;
            }
            zeros = if byte == 0 { zeros + 1 } else { 0 };
            bytes.push(byte);
        }
        Self { bytes, next: 0 }
    }

    fn bits(&mut self, count: usize) -> Result<u32> {
        let mut value = 0;
        for _ in 0..count {
            let byte = self.bytes.get(self.next / 8).ok_or(Invalid)?;
            value = value << 1 | u32::from(byte >> (7 - self.next % 8) & 1);
            self.next += 1;
        }
        Ok(value)
    }

    fn flag(&mut self) -> Result<bool> {
        Ok(self.bits(1)? == 1)
    }

    /// Exp-Golomb, unsigned.
    fn number(&mut self) -> Result<u32> {
        let mut zeros = 0;
        while !self.flag()? {
            zeros += 1;
            if zeros == 32 {
                return Err(Invalid);
            }
        }
        Ok((1 << zeros) - 1 + self.bits(zeros)?)
    }

    /// Exp-Golomb, signed.
    fn signed(&mut self) -> Result<i32> {
        let value = self.number()?;
        let half = i32::try_from(value.div_ceil(2)).map_err(|_| Invalid)?;
        Ok(if value % 2 == 1 { half } else { -half })
    }

    fn skip_scaling_list(&mut self, size: usize) -> Result<()> {
        let (mut last, mut next) = (8, 8);
        for _ in 0..size {
            if next != 0 {
                next = (last + self.signed()? % 256).rem_euclid(256);
            }
            if next != 0 {
                last = next;
            }
        }
        Ok(())
    }

    /// The size left after cropping, if the pictures are 8-bit 4:2:0 frames
    /// within our limits as they are stored too.
    fn visible_size(&mut self) -> Result<(u32, u32)> {
        let profile = self.bits(8)?;
        self.bits(16)?; // Constraints and level.
        self.number()?;
        if matches!(
            profile,
            100 | 110 | 122 | 244 | 44 | 83 | 86 | 118 | 128 | 138 | 139 | 134 | 135
        ) {
            // 4:2:0, and no bits beyond 8 in either plane.
            if (self.number()?, self.number()?, self.number()?) != (1, 0, 0) {
                return Err(Refusal::Color.into());
            }
            self.flag()?;
            if self.flag()? {
                for list in 0..8 {
                    if self.flag()? {
                        self.skip_scaling_list(if list < 6 { 16 } else { 64 })?;
                    }
                }
            }
        }
        self.number()?;
        match self.number()? {
            0 => {
                self.number()?;
            }
            1 => {
                self.flag()?;
                self.signed()?;
                self.signed()?;
                let cycle = self.number()?;
                if cycle > 255 {
                    return Err(Invalid);
                }
                for _ in 0..cycle {
                    self.signed()?;
                }
            }
            2 => {}
            _ => return Err(Invalid),
        }
        if self.number()? > MAX_REFERENCES {
            return Err(Invalid);
        }
        self.flag()?;
        let mut side = || {
            let blocks = self.number()?.checked_add(1).ok_or(Invalid)?;
            blocks.checked_mul(16).ok_or(Invalid)
        };
        let (width, height) = (side()?, side()?);
        if !self.flag()? {
            return Err(Refusal::Interlaced.into());
        }
        // Whole 16×16 blocks: 1080 rows are stored as 1088.
        if width.max(height) > 1920 || width.min(height) > 1088 {
            return Err(Refusal::Size(width, height).into());
        }
        self.flag()?;
        if !self.flag()? {
            return Ok((width, height));
        }
        let mut cropped = |side: u32| {
            let edges = self.number()?.checked_add(self.number()?);
            let pixels = edges.and_then(|edges| edges.checked_mul(2));
            pixels.and_then(|n| side.checked_sub(n)).ok_or(Invalid)
        };
        Ok((cropped(width)?, cropped(height)?))
    }

    /// What comes behind the size: the start of the usability information
    /// (E.1.1), if there is any. Like Chromium this goes by the stream alone:
    /// two of five phone clips had a `colr` box that said otherwise.
    fn colors(&mut self, height: u32) -> Result<Colors> {
        let (mut matrix, mut range) = (None, Range::Limited);
        if self.flag()? {
            // The shape of a pixel, by number or else as a ratio.
            if self.flag()? && self.bits(8)? == 255 {
                self.bits(32)?;
            }
            // Whether overscan is fine.
            if self.flag()? {
                self.flag()?;
            }
            if self.flag()? {
                self.bits(3)?;
                if self.flag()? {
                    range = Range::Full;
                }
                if self.flag()? {
                    self.bits(16)?; // Primaries and transfer.
                    matrix = Some(self.bits(8)?);
                }
            }
        }
        Ok(Colors::of(matrix, range, height))
    }
}

/// What a file says of its pictures isn't what its stream says: a decoder
/// allocates for the stream's own size, and gives up on others midway.
#[test]
fn refuses_a_stream_beyond_what_it_may_be() {
    /// Writes a parameter set, most significant bit first.
    struct Writer(Vec<u8>, usize);
    impl Writer {
        fn bits(&mut self, value: u32, count: usize) {
            for i in (0..count).rev() {
                if self.1.is_multiple_of(8) {
                    self.0.push(0);
                }
                let last = self.0.last_mut().unwrap();
                *last |= u8::from(value >> i & 1 == 1) << (7 - self.1 % 8);
                self.1 += 1;
            }
        }
        fn number(&mut self, value: u32) {
            let count = usize::try_from((value + 1).ilog2()).unwrap();
            self.bits(0, count);
            self.bits(value + 1, count + 1);
        }
    }
    // Color, extra bits, references, blocks across and down, whether
    // frames only, and rows cut off in pairs.
    let sps = |color, depth, references, wide: u32, high: u32, frames, cut| {
        let mut sps = Writer(vec![0x67, 100, 0, 40], 0);
        for value in [0, color, depth, depth] {
            sps.number(value);
        }
        sps.bits(0, 2);
        for value in [0, 2, references] {
            sps.number(value);
        }
        sps.bits(0, 1);
        sps.number(wide - 1);
        sps.number(high - 1);
        sps.bits(frames, 1);
        sps.bits(0b11, 2);
        for value in [0, 0, 0, cut] {
            sps.number(value);
        }
        sps.bits(0b01, 2);
        sps.0
    };
    for (sps, expected) in [
        (sps(1, 0, 16, 120, 68, 1, 4), Ok(())),
        (sps(1, 0, 17, 120, 68, 1, 4), Err(Invalid)),
        (sps(1, 0, 1, 120, 68, 1, 3), Err(Invalid)),
        (sps(1, 0, 1, 120, 68, 1, 545), Err(Invalid)),
        (sps(2, 0, 1, 120, 68, 1, 4), Err(Refusal::Color.into())),
        (sps(1, 2, 1, 120, 68, 1, 4), Err(Refusal::Color.into())),
        (sps(1, 0, 1, 120, 68, 0, 4), Err(Refusal::Interlaced.into())),
        (
            sps(1, 0, 1, 256, 68, 1, 4),
            Err(Refusal::Size(4096, 1088).into()),
        ),
        (
            sps(1, 0, 1, 120, 69, 1, 12),
            Err(Refusal::Size(1920, 1104).into()),
        ),
        (sps(1, 0, 1, 1 << 30, 1, 1, 0), Err(Invalid)),
        (vec![0x67, 100, 0, 40], Err(Invalid)),
        (vec![0x67, 100, 0, 40, 0, 0, 0, 0, 0, 0], Err(Invalid)),
    ] {
        let mut record = vec![1, 100, 0, 40, 255, 225, 0];
        record.push(u8::try_from(sps.len()).unwrap());
        record.extend_from_slice(&sps);
        record.extend_from_slice(&[1, 0, 1, 0x68]);
        let avc = Avc::parse(&record, 1920, 1080);
        assert_eq!(
            avc.as_ref().map(|_| ()).map_err(|&e| e),
            expected,
            "{sps:x?}"
        );
        let Ok(avc) = avc else {
            continue;
        };
        let nal = |nal: &[u8]| [&u32::try_from(nal.len()).unwrap().to_be_bytes(), nal].concat();
        let mut other = sps.clone();
        other[3] = 51;
        for (packet, expected) in [
            ([nal(&sps), nal(&[0x65])].concat(), Ok(true)),
            (nal(&[0x41]), Ok(false)),
            (
                [nal(&other), nal(&[0x65])].concat(),
                Err(Refusal::Changes.into()),
            ),
            ([nal(&[0x65]), vec![0; 3]].concat(), Ok(true)),
            (nal(&[&[6, 0, 0, 1], &other[..]].concat()), Err(Invalid)),
            (nal(&[0xe5]), Err(Invalid)),
            (vec![0, 0, 0, 2, 0x41], Err(Invalid)),
            (vec![0; 4], Err(Invalid)),
        ] {
            assert_eq!(avc.check(&packet), expected, "{packet:x?}");
        }
    }
}

/// Streams needn't say how their colors are stored, as x264's don't by default.
#[test]
fn guesses_colors_that_a_stream_leaves_out() {
    let sd = Colors::of(Some(6), Range::Limited, 0);
    let sd_full = Colors::of(Some(6), Range::Full, 0);
    let hd = Colors::of(Some(1), Range::Limited, 0);
    // Usability information, the shape of a pixel, overscan and colors, each
    // behind a flag. Colors are a format, the range and, behind another flag,
    // primaries, transfer and matrix.
    for (written, height, expected) in [
        ("0", 718, sd),
        ("0", 720, hd),
        ("1 0 0 0", 720, hd),
        ("1 0 0 1 101 1 0", 720, sd_full),
        (
            "1 1 00000001 1 1 1 101 0 1 00000010 00000010 00000010",
            720,
            hd,
        ),
        // Another shape, 2:1, is written out.
        (
            "1 1 11111111 0000000000000010 0000000000000001 0 1 101 0 1 00000110 00000110 00000110",
            720,
            sd,
        ),
    ] {
        let digits: Vec<_> = written.bytes().filter(|&digit| digit != b' ').collect();
        let byte = |digits: &[u8]| {
            let set = |(i, &digit)| u8::from(digit == b'1') << (7 - i);
            digits.iter().enumerate().map(set).sum()
        };
        let bytes = digits.chunks(8).map(byte).collect();
        let mut bits = Bits { bytes, next: 0 };
        assert_eq!(bits.colors(height), Ok(expected), "{written} at {height}");
    }
}
