//! Sound at a file's own rate, to the 48 kHz that the clip's clock counts.
use crate::{checkpoint, Error, RATE};
use std::f32::consts::PI;
use std::sync::atomic::AtomicBool;

/// One of our samples is made from this many of the file's on either side.
const HALF: usize = 32;
/// What passes, as a share of all the file's rate can hold: at 44.1 kHz that
/// is up to 18 kHz whole, and nothing from 24 kHz.
const CUTOFF: f32 = 0.914;

/// `count` samples at 48 kHz, the first at `input[start]`. What the file has
/// before that and past the end still shapes the edges.
pub(super) fn resample(
    input: &[i16],
    rate: u16,
    start: usize,
    count: usize,
    output: &mut Vec<i16>,
    cancel: &AtomicBool,
) -> Result<(), Error> {
    // Ours fall on so many places between two of the file's: 160 at 44.1 kHz.
    let common = common_divisor(RATE, rate);
    let (places, step) = (RATE / common, usize::from(rate / common));
    let before = HALF - 1;
    let filters: Vec<_> = (0..places)
        .map(|place| filter(f32::from(place) / f32::from(places)))
        .collect();
    for n in 0..count {
        checkpoint(cancel)?;
        let at = n * step;
        let nearest = start + at / filters.len();
        let filter = &filters[at % filters.len()];
        // Its window may start before the first sample or end after the last.
        let missing = before.saturating_sub(nearest);
        let first = nearest.saturating_sub(before);
        let window = input.get(first..).unwrap_or_default();
        let sum = window.iter().zip(&filter[missing..]);
        output.push(sample(sum.map(|(&s, tap)| f32::from(s) * tap).sum()));
    }
    Ok(())
}

fn common_divisor(a: u16, b: u16) -> u16 {
    if b == 0 {
        a
    } else {
        common_divisor(b, a % b)
    }
}

/// A sinc in a Blackman window, for a sample `past` the window's `HALF`th by a
/// part of one. Its sum is one: steady sound keeps its level at every place.
fn filter(past: f32) -> [f32; 2 * HALF] {
    let half = f32::from(u8::try_from(HALF).expect("a small window"));
    let mut distance = -half - past;
    let taps: [f32; 2 * HALF] = std::array::from_fn(|_| {
        distance += 1.;
        let x = PI * distance;
        let sinc = if x == 0. {
            1.
        } else {
            (CUTOFF * x).sin() / (CUTOFF * x)
        };
        sinc * (0.42 + 0.5 * (x / half).cos() + 0.08 * (2. * x / half).cos())
    });
    let sum: f32 = taps.iter().sum();
    taps.map(|tap| tap / sum)
}

#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "rounded, and `as` holds what is too loud at the loudest"
)]
fn sample(value: f32) -> i16 {
    value.round() as i16
}

/// Sound that starts at once, as in a clip without an edit list, is shaped as
/// if silence came before it.
#[test]
fn starts_and_ends_in_silence() {
    let converted = |input: &[i16], start| {
        let mut output = Vec::new();
        resample(
            input,
            44_100,
            start,
            320,
            &mut output,
            &AtomicBool::new(false),
        )
        .unwrap();
        output
    };
    let sound = [10_000; 294]; // As long as 320 of ours.
    let mut padded = [0; 494];
    padded[100..394].copy_from_slice(&sound);
    assert_eq!(converted(&sound, 0), converted(&padded, 100));
}
