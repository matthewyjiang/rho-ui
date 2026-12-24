//! A clip's sound: AAC at the file's rate and channels in, and mono at 48 kHz
//! out. All three systems only decode, so that a clip sounds alike on each.
use crate::Error::{self, Invalid};
use crate::{checkpoint, native, resample::resample, Refusal, RATE};
use std::sync::atomic::AtomicBool;

/// Samples of each channel in an AAC-LC packet.
pub(super) const PACKET: usize = 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Format {
    pub rate: u16,
    /// One or two.
    pub channels: u16,
}

impl Format {
    /// From an MPEG-4 `AudioSpecificConfig` (ISO 14496-3, 1.6.2.1).
    pub(super) fn parse(config: &[u8]) -> Result<Self, Refusal> {
        let (&start, tail) = config.split_first_chunk().ok_or(Refusal::Sound(None))?;
        let bits = u16::from_be_bytes(start);
        let kind = bits >> 11;
        // High efficiency by its own kind, or by a tail that others ignore.
        // Where neither says so, its decoder fails, or plays the core alone.
        if matches!(kind, 5 | 29) || matches!(tail, [0x56, 0xe5, 0x80..=0xff, ..]) {
            return Err(Refusal::Sound(Some("HE-AAC")));
        }
        let rate = match bits >> 7 & 15 {
            3 => 48_000,
            4 => 44_100,
            5 => 32_000,
            6 => 24_000,
            7 => 22_050,
            8 => 16_000,
            9 => 12_000,
            10 => 11_025,
            11 => 8_000,
            _ => return Err(Refusal::Sound(None)),
        };
        let channels = match bits >> 3 & 15 {
            channels @ (1 | 2) => channels,
            0 => return Err(Refusal::Sound(None)), // Told in the packets.
            _ => return Err(Refusal::Sound(Some("Surround"))),
        };
        // Low complexity, 1024 samples a packet, and no high-efficiency part.
        if kind != 2 || bits & 7 != 0 || !matches!(tail, [] | [0x56, 0xe5, 0]) {
            return Err(Refusal::Sound(None));
        }
        Ok(Self { rate, channels })
    }

    /// How many samples at 48 kHz last as long as `samples` at this rate.
    pub(super) fn at_48k(self, samples: usize) -> usize {
        (samples * usize::from(RATE)).div_ceil(self.rate.into())
    }
}

/// Silence that a recorder left out, before the packet of this index.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Gap {
    pub packet: usize,
    pub samples: usize,
}

/// When the packets sound, in samples at the file's rate.
#[derive(Debug, Eq, PartialEq)]
pub(super) struct Timing {
    pub gaps: Vec<Gap>,
    /// The end of the last packet, gaps included.
    pub end: usize,
}

impl Timing {
    /// Android times each packet by its clock, which strays from the sound's by
    /// part of a packet, and jumps where the recording started late. Packets
    /// follow each other unless one is due more than a whole packet later.
    pub(super) fn new(durations: &[usize]) -> Result<Self, Error> {
        let mut gaps = Vec::new();
        let (mut due, mut end) = (0, 0);
        for (packet, duration) in durations.iter().enumerate() {
            if due > end + PACKET {
                let samples = due - end;
                gaps.push(Gap { packet, samples });
                end = due;
            } else if end > due + PACKET {
                return Err(Refusal::SoundTiming.into());
            }
            due += duration;
            end += PACKET;
        }
        // The last one is shorter where the encoder had to fill it up.
        let last = *durations.last().ok_or(Invalid)?;
        end -= PACKET - last.min(PACKET);
        Ok(Self { gaps, end })
    }
}

pub(super) struct Aac<'a> {
    pub config: &'a [u8],
    pub format: Format,
    pub packets: Vec<&'a [u8]>,
    pub gaps: Vec<Gap>,
    /// Samples before the first to play: at least what the encoder put there.
    pub start: usize,
    pub playable: usize,
}

impl Aac<'_> {
    /// Samples of memory to decode in and to convert in, for a clip that lasts
    /// `duration`. At 48 kHz one buffer does for both.
    fn buffers(&self, duration: usize) -> (usize, usize) {
        let packets = self.packets.len() * PACKET;
        let silence: usize = self.gaps.iter().map(|gap| gap.samples).sum();
        let decoded = (packets * usize::from(self.format.channels)).max(packets + silence);
        if self.format.rate == RATE {
            (decoded.max(duration), 0)
        } else {
            (decoded, duration)
        }
    }

    pub(super) fn room(&self, duration: usize) -> usize {
        let (decoded, converted) = self.buffers(duration);
        decoded + converted
    }

    /// What there is to play, with room to extend it to `duration`.
    pub(super) fn samples(&self, duration: usize, cancel: &AtomicBool) -> Result<Vec<i16>, Error> {
        let (decoded, converted) = self.buffers(duration);
        let count = self.packets.len() * PACKET;
        let mut pcm = reserve(decoded)?;
        pcm.resize(count * usize::from(self.format.channels), 0);
        checkpoint(cancel)?;
        native::audio(self, &mut pcm, cancel)?;
        checkpoint(cancel)?;
        if self.format.channels == 2 {
            for i in 0..count {
                pcm[i] = pcm[2 * i].midpoint(pcm[2 * i + 1]);
            }
            pcm.truncate(count);
        }
        insert(&self.gaps, &mut pcm);
        if self.format.rate == RATE {
            pcm.copy_within(self.start..self.start + self.playable, 0);
            pcm.truncate(self.playable);
            return Ok(pcm);
        }
        let mut output = reserve(converted)?;
        let playable = self.format.at_48k(self.playable);
        let rate = self.format.rate;
        resample(&pcm, rate, self.start, playable, &mut output, cancel)?;
        Ok(output)
    }
}

/// Moves the packets after each gap back by it, the last ones first.
fn insert(gaps: &[Gap], pcm: &mut Vec<i16>) {
    let mut end = pcm.len();
    let mut shift: usize = gaps.iter().map(|gap| gap.samples).sum();
    pcm.resize(end + shift, 0);
    for gap in gaps.iter().rev() {
        let first = gap.packet * PACKET;
        pcm.copy_within(first..end, first + shift);
        shift -= gap.samples;
        pcm[first + shift..][..gap.samples].fill(0);
        end = first;
    }
}

pub(super) fn reserve(samples: usize) -> Result<Vec<i16>, Error> {
    let mut pcm = Vec::new();
    pcm.try_reserve_exact(samples)
        .map_err(|_| Error::Allocation)?;
    Ok(pcm)
}

#[test]
fn takes_only_low_complexity_mono_and_stereo() {
    let format = |rate, channels| Ok(Format { rate, channels });
    let other = Err(Refusal::Sound(None));
    let named = |name| Err(Refusal::Sound(Some(name)));
    for (config, expected) in [
        (&[0x11, 0x88][..], format(48_000, 1)),
        (&[0x11, 0x90], format(48_000, 2)),
        (&[0x12, 0x10], format(44_100, 2)),
        (&[0x15, 0x88], format(8_000, 1)),
        (&[0x12, 0x10, 0x56, 0xe5, 0], format(44_100, 2)),
        // HE-AAC by its kind, with parametric stereo, and by its tail.
        (&[0x2b, 0x92, 0x08, 0], named("HE-AAC")),
        (&[0xeb, 0x8a, 0x08, 0], named("HE-AAC")),
        (&[0x13, 0x90, 0x56, 0xe5, 0xa0], named("HE-AAC")),
        (&[0x11, 0xb0], named("Surround")),
        (&[0x11, 0x80], other), // Channels told in the packets.
        (&[0x10, 0x10], other), // 96 kHz.
        (&[0x0a, 0x10], other), // Main profile.
        (&[0x12, 0x14], other), // 960 samples a packet.
        (&[0x12], other),
    ] {
        assert_eq!(Format::parse(config), expected, "{config:x?}");
    }
}

/// What Android phones write: the first packets apart, then each some samples
/// off. A small stray must not cut the sound up, and a real gap not be lost.
#[test]
fn keeps_sound_in_step_across_a_gap() {
    let refused = Err(Refusal::SoundTiming.into());
    let timing = |gaps: &[(usize, usize)], end| {
        let gap = |&(packet, samples)| Gap { packet, samples };
        let gaps = gaps.iter().map(gap).collect();
        Ok(Timing { gaps, end })
    };
    for (durations, expected) in [
        (&[1024, 1024, 100][..], timing(&[], 2148)),
        (&[1896, 1023, 1025, 1024], timing(&[], 4096)),
        (&[2048, 1024], timing(&[], 2048)),
        (&[2049, 1024], timing(&[(1, 1025)], 3073)),
        (
            &[1024, 11_814, 1500, 3000, 0],
            timing(&[(2, 10_790), (4, 2452)], 17_338),
        ),
        (&[512, 512, 512], timing(&[], 2560)),
        (&[512, 512, 512, 512], refused),
        (&[], Err(Invalid)),
    ] {
        assert_eq!(Timing::new(durations), expected, "{durations:?}");
    }
    let mut pcm: Vec<i16> = [1, 2, 3, 4].iter().flat_map(|&n| [n; PACKET]).collect();
    let gaps = [(1, 7), (3, 2000)].map(|(packet, samples)| Gap { packet, samples });
    insert(&gaps, &mut pcm);
    let runs: Vec<_> = pcm
        .chunk_by(|a, b| a == b)
        .map(|run| (run[0], run.len()))
        .collect();
    assert_eq!(
        runs,
        [
            (1, 1024),
            (0, 7),
            (2, 1024),
            (3, 1024),
            (0, 2000),
            (4, 1024)
        ]
    );
}
