//! Original `bars.mp4`: 8 frames of 128×96 grayscale (column x/16 == frame
//! is white, others black), 8 Hz. Each 6000-sample mono period starts with
//! 3000 samples of half-scale sine at 400 + 320*frame Hz, then silence.
//! Encoded locally with libavformat, libx264 (no B frames) and AAC-LC.
//! `long.mp4`, for `rho-ui`'s tests: 20 s of white in silence, encoded alike.
#![cfg(any(target_os = "linux", target_os = "macos", windows))]
use rho_ui_media::{
    progress, reserve, Clip, Decode, Error, Payload, Picture, Refusal, INPUT_LIMIT,
};
use std::io::Write as _;
use std::sync::Arc;

mod decoder;
use decoder::{decode, decoded, picture, released, serial, started, BARS};

/// The slot also bounds the host read and storage retained by playback.
#[test]
fn refuses_concurrent_reads_and_releases_after_rejection() {
    let _serial = serial();
    let permit = reserve().unwrap();
    assert_eq!(reserve().unwrap_err(), Error::Busy);
    assert_eq!(
        permit.decode(vec![0; INPUT_LIMIT + 1]).unwrap_err(),
        Error::Budget {
            payload: Payload::Input,
            requested: INPUT_LIMIT + 1,
            limit: INPUT_LIMIT,
        }
    );
    assert_eq!(decode(&BARS[..BARS.len() - 1]).unwrap_err(), Error::Invalid);
    let mut bytes = BARS.to_vec();
    let entry = bytes.windows(4).rposition(|name| name == b"avc1").unwrap() + 4;
    bytes[entry + 24..entry + 26].copy_from_slice(&65534u16.to_be_bytes());
    assert_eq!(decode(&bytes).unwrap_err(), Refusal::Size(65534, 96).into());
    released();
}

#[test]
fn rejects_external_references_instead_of_resolving_them() {
    let _serial = serial();
    let mut bytes = BARS.to_vec();
    let url = bytes.windows(4).position(|name| name == b"url ").unwrap();
    bytes[url + 7] = 0;
    assert_eq!(decode(&bytes).unwrap_err(), Refusal::Layout.into());
}

#[test]
fn system_avc_aac_timeline_or_diagnosed_missing_component() {
    let _serial = started();
    let Some(clip) = decoded(BARS) else {
        return;
    };
    let playback = Arc::clone(&clip);
    drop(clip);
    assert_eq!(reserve().unwrap_err(), Error::Busy);
    assert_timeline(&playback);
    drop(playback);
    released();
    writeln!(
        std::io::stderr(),
        "AVC/AAC: 8 NV12 markers and 48000 PCM samples aligned; seeks 4,2,0"
    )
    .unwrap();
}

/// The same High profile pictures fit both Level 1b and Level 1.1. Some
/// decoders treat their SPS level codes differently, even at the same size.
#[test]
fn high_profile_level_1_1_timeline() {
    let _serial = started();
    let mut bytes = BARS.to_vec();
    let avcc = bytes.windows(4).position(|name| name == b"avcC").unwrap() + 4;
    // Keep the record and its single SPS consistent; no picture data changes.
    for start in [avcc, avcc + 8] {
        assert_eq!(&bytes[start + 1..start + 4], &[100, 0, 9]);
        bytes[start + 3] = 11;
    }
    let Some(clip) = decoded(&bytes) else {
        return;
    };
    assert_timeline(&clip);
    writeln!(
        std::io::stderr(),
        "Level 1.1: 8 NV12 and PCM markers aligned"
    )
    .unwrap();
}

/// A second original fixture alternates solid red and blue. Gray bars alone
/// cannot distinguish packed UV from VU or separate chroma planes.
#[test]
fn preserves_nv12_chroma_order() {
    let _serial = started();
    let Some(clip) = decoded(include_bytes!("chroma.mp4")) else {
        return;
    };
    for frame in 0..8 {
        let uv = &picture(&clip, frame * 6000).nv12[128 * 96..];
        for &[u, v] in uv.as_chunks::<2>().0 {
            assert_eq!((u > 128, v > 128), (frame % 2 == 1, frame % 2 == 0));
        }
    }
    writeln!(std::io::stderr(), "NV12: 8 red/blue chroma markers").unwrap();
}

/// Bars at three quarters of full strength come out as they went in, within
/// what 8 bits lose, so each decoder hands the values over as they are stored.
/// A wrong matrix or range is off by 12 or more. libswscale converted the
/// bars, and libx264 encoded them and named the matrix and range:
/// `ffmpeg -i bars.png -vf scale=out_color_matrix=bt709:out_range=full,format=yuv420p
/// -c:v libx264 -qp 20 -x264-params colormatrix=bt709:fullrange=on bt709-full.mp4`
/// `chroma.mp4` has BT.601 in the limited range, and says neither.
/// At `-qp 4` macOS's software decoder loses the jump of the red difference from
/// green to magenta in the full range, and is wrong from there on.
#[test]
fn colors_come_out_as_they_went_in() {
    let _serial = started();
    let bars = [0b111, 0b110, 0b011, 0b010, 0b101, 0b100, 0b001, 0]
        .map(|bits| [4, 2, 1].map(|bit| if bits & bit == 0 { 0 } else { 191 }));
    let red = [[255, 0, 0]; 8];
    for (name, bytes, expected) in [
        ("chroma", &include_bytes!("chroma.mp4")[..], red),
        ("bt601-full", include_bytes!("bt601-full.mp4"), bars),
        ("bt709", include_bytes!("bt709.mp4"), bars),
        ("bt709-full", include_bytes!("bt709-full.mp4"), bars),
    ] {
        let Some(clip) = decoded(bytes) else {
            return;
        };
        let nv12 = &picture(&clip, 0).nv12;
        for (bar, expected) in expected.into_iter().enumerate() {
            let (luma, chroma) = clip.stored(16 * bar + 8, 48);
            let shown = clip
                .colors()
                .rgb([nv12[luma]; 4], [nv12[chroma], nv12[chroma + 1]]);
            let off = shown
                .iter()
                .zip(expected)
                .map(|(a, b): (&u8, _)| a.abs_diff(b));
            assert!(
                off.max() <= Some(3),
                "{name}, bar {bar}: {shown:?}, not {expected:?}"
            );
        }
    }
}

/// A 134×104 picture in a 144×112 coded frame. The four quadrants meet at
/// (64, 64): Y changes across both axes, U across rows and V across columns.
#[test]
fn packs_visible_rows_of_both_nv12_planes() {
    let _serial = started();
    let Some(clip) = decoded(include_bytes!("aperture.mp4")) else {
        return;
    };
    assert_eq!(clip.dimensions(), (134, 104));
    for frame in 0..3 {
        let picture = picture(&clip, frame * 2000);
        let (luma, chroma) = picture.nv12.split_at(134 * 104);
        for (y, row) in luma.as_chunks::<134>().0.iter().enumerate() {
            for (x, &value) in row.iter().enumerate() {
                assert_eq!(value > 128, (x >= 64) != (y >= 64), "Y at {x},{y}");
            }
        }
        for (y, row) in chroma.as_chunks::<134>().0.iter().enumerate() {
            for (x, &[u, v]) in row.as_chunks::<2>().0.iter().enumerate() {
                assert_eq!((u > 128, v > 128), (y >= 32, x >= 32), "UV at {x},{y}");
            }
        }
    }
}

/// `reordered.mp4`: 20 pictures whose 8 bars (column x/16) spell their number
/// in binary, three ninetieths of a second apart but for every fourth, which
/// is two late. Encoded with libx264's default B-frames, cut behind the first
/// picture with `ffmpeg -ss 0.034 -c copy`. Its SPS says nothing of reordering
/// and marks the values as full range, like some recorders' and most phones'.
/// A decoder that returns fewer pictures, or an adapter that counts them,
/// shows others from there on.
#[test]
fn shows_each_reordered_picture_at_its_own_time() {
    let _serial = started();
    let Some(clip) = decoded(include_bytes!("reordered.mp4")) else {
        return;
    };
    let start = |n: usize| (3 * n + if n % 4 == 2 { 2 } else { 0 } - 3) * 48_000 / 90;
    for n in 1..20 {
        // The last one lasts three ninetieths.
        let end = if n == 19 { 30_400 } else { start(n + 1) };
        for sample in [start(n), end - 1] {
            let row = &picture(&clip, sample).nv12[128 * 48..];
            let shown = (0..8).fold(0, |bits, bar| {
                bits | usize::from(row[16 * bar + 8] > 128) << bar
            });
            assert_eq!(shown, n, "at sample {sample}");
        }
    }
    assert_eq!(clip.pcm().len(), 30_400);
}

/// Nothing is shown then, and the reason stays. Windows' decoder leaves the
/// picture out without an error.
#[test]
fn a_first_picture_that_fails_refuses_the_clip() {
    let _serial = started();
    let mut bytes = BARS.to_vec();
    // The slice of the first packet, behind its length and type.
    bytes[846..892].fill(1);
    let error = decode(&bytes).unwrap_err();
    assert!(
        matches!(
            error,
            Error::Decode(_) | Error::Output { .. } | Error::Pictures(_) | Error::Unavailable(_)
        ),
        "{error:?}"
    );
}

/// `tones.mp4` has 601 Hz on the left and 2,503 Hz on the right, at 44.1 kHz.
/// `ffmpeg -f lavfi -i color=black:s=128x96:r=5:d=1 -f lavfi -i
/// "aevalsrc=0.5*sin(2*PI*601*t)|0.5*sin(2*PI*2503*t):s=44100:d=1" -c:v libx264
/// -bf 0 -c:a aac -aac_coder fast -b:a 128k -map_metadata -1 -fflags +bitexact
/// tones.mp4`
#[test]
fn mixes_and_converts_stereo() {
    let _serial = started();
    if let Some(clip) = decoded(include_bytes!("tones.mp4")) {
        assert_tones(&clip);
    }
}

/// `low.mp4` is encoded alike, but in mono at 22.05 kHz, where a decoder may
/// take the sound for HE-AAC and double the rate: 64 kbit/s of
/// `0.25*sin(2*PI*601*t)+0.25*sin(2*PI*2503*t):s=22050`, less the `56e500` in
/// its `esds` that says it isn't HE-AAC.
#[test]
fn keeps_a_low_rate_as_the_file_has_it() {
    let _serial = started();
    if let Some(clip) = decoded(include_bytes!("low.mp4")) {
        assert_tones(&clip);
    }
}

/// A second of 601 and 2,503 Hz, which together repeat only after that second,
/// each at a quarter of full scale. Both must be in step from start to end:
/// one sample late already turns a third of the higher one's sine to cosine.
fn assert_tones(clip: &Clip) {
    let pcm = clip.pcm();
    assert_eq!(pcm.len(), 48_000, "samples in a second");
    for hertz in [601., 2503.] {
        let mut n = 0.;
        for (tenth, block) in pcm.as_chunks::<4800>().0.iter().enumerate() {
            let (mut sine, mut cosine) = (0., 0.);
            for &sample in block {
                let (sin, cos) = (std::f64::consts::TAU * hertz * n / 48_000.).sin_cos();
                sine += f64::from(sample) * sin / 2400. / 8192.;
                cosine += f64::from(sample) * cos / 2400. / 8192.;
                n += 1.;
            }
            assert!(
                (sine - 1.).abs() < 0.1 && cosine.abs() < 0.1,
                "{hertz} Hz in tenth {tenth}: {sine:.2} in step, {cosine:.2} not"
            );
        }
    }
}

fn assert_timeline(clip: &Clip) {
    assert_eq!(clip.dimensions(), (128, 96), "coded frame size");
    for k in (0..8).chain([4, 2, 0]) {
        let (still, pcm) = (picture(clip, k * 6000), &clip.pcm()[k * 6000..]);
        let nv12 = &still.nv12;
        assert_eq!(nv12.len(), 128 * 96 * 3 / 2, "packed NV12 length");
        // Both chroma planes are constant neutral gray, even across the bar.
        assert!(
            nv12[128 * 96..].iter().all(|&c| c == 128),
            "non-neutral chroma at {k}/8 s"
        );
        let y = &nv12[128 * 48..];
        for col in 0..8 {
            assert_eq!(y[16 * col + 8] > 128, col == k, "video frame at {k}/8 s");
        }
        // Count positive crossings away from AAC transients: 2400 samples
        // span exactly 1/20 s. An endpoint crossing can land on either side.
        let cycles = pcm[300..2700]
            .windows(2)
            .filter(|p| p[0] < 0 && p[1] >= 0)
            .count();
        assert!(
            cycles.abs_diff(20 + k * 16) <= 1,
            "audio at {k}/8 s: {cycles}"
        );
        assert!(
            pcm[4000..5000].iter().all(|n| n.unsigned_abs() < 1024),
            "quiet half at {k}/8 s"
        );
        assert_eq!(picture(clip, k * 6000 + 5999).index, k, "seek within frame");
    }
    assert_eq!(clip.pcm().len(), 48_000, "PCM length");
}

/// Flat sample tables must not turn a fragmented movie into a successful prefix.
#[test]
fn refuses_fragmented_media_even_with_a_flat_lead_in() {
    let _serial = serial();
    let mut bytes = BARS.to_vec();
    bytes.extend_from_slice(b"\0\0\0\x08moof");
    assert_eq!(decode(&bytes).unwrap_err(), Refusal::Fragmented.into());
}

/// Excluded tracks must not become visible or audible just because they decode.
#[test]
fn rejects_disabled_or_non_movie_tracks() {
    let _serial = serial();
    let headers: Vec<_> = BARS
        .windows(4)
        .enumerate()
        .filter_map(|(i, name)| (name == b"tkhd").then_some(i))
        .collect();
    assert_eq!(headers.len(), 2);
    for header in headers {
        for flag in [1, 2] {
            let mut bytes = BARS.to_vec();
            bytes[header + 7] &= !flag;
            assert_eq!(
                decode(&bytes).unwrap_err(),
                Refusal::Tracks.into(),
                "accepted track at {header} without flag {flag}"
            );
        }
    }
}
