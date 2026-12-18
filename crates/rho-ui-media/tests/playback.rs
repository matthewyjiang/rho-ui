//! Original `bars.mp4`: 8 frames of 128×96 grayscale (column x/16 == frame
//! is white, others black), 8 Hz. Each 6000-sample mono period starts with
//! 3000 samples of half-scale sine at 400 + 320*frame Hz, then silence.
//! Encoded locally with libavformat, libx264 (no B frames) and AAC-LC.
#![cfg(any(target_os = "linux", target_os = "macos", windows))]
use rho_ui_media::{Clip, Error, Limits};
use std::io::Write as _;
const BARS: &[u8] = include_bytes!("bars.mp4");
const LIMITS: Limits = Limits {
    input: BARS.len(),
    decoded: 8 * 128 * 96 * 3 / 2 + 48 * 1024 * 2,
};

#[test]
fn rejects_truncated_and_out_of_budget_media_before_decoding() {
    assert_eq!(
        Clip::decode(&BARS[..BARS.len() - 1], LIMITS).unwrap_err(),
        Error::Invalid
    );
    let limit = LIMITS.decoded - 1;
    assert_eq!(
        Clip::decode(
            BARS,
            Limits {
                decoded: limit,
                ..LIMITS
            }
        )
        .unwrap_err(),
        Error::Budget {
            payload: "decoded",
            requested: LIMITS.decoded,
            limit
        }
    );
}

#[test]
fn rejects_external_references_instead_of_resolving_them() {
    let mut bytes = BARS.to_vec();
    let url = bytes.windows(4).position(|name| name == b"url ").unwrap();
    bytes[url + 7] = 0;
    assert_eq!(
        Clip::decode(&bytes, LIMITS).unwrap_err(),
        Error::Unsupported
    );
}

#[test]
fn system_avc_aac_timeline_or_diagnosed_missing_component() {
    if let Err(error) = rho_ui_media::check_support() {
        assert!(
            matches!(error, Error::Unavailable(_)),
            "system initialization failed: {error:?}"
        );
        assert_eq!(Clip::decode(BARS, LIMITS).unwrap_err(), error);
        writeln!(
            std::io::stderr(),
            "AVC/AAC NOT DECODED: {error:?}; verified unavailable path"
        )
        .unwrap();
        return;
    }
    let clip = Clip::decode(BARS, LIMITS).expect("requires the system H.264 and AAC decoders");
    assert_timeline(&clip);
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
    let mut bytes = BARS.to_vec();
    let avcc = bytes.windows(4).position(|name| name == b"avcC").unwrap() + 4;
    // Keep the record and its single SPS consistent; no picture data changes.
    for start in [avcc, avcc + 8] {
        assert_eq!(&bytes[start + 1..start + 4], &[100, 0, 9]);
        bytes[start + 3] = 11;
    }
    if let Err(error) = rho_ui_media::check_support() {
        assert!(
            matches!(error, Error::Unavailable(_)),
            "system initialization failed: {error:?}"
        );
        assert_eq!(Clip::decode(&bytes, LIMITS).unwrap_err(), error);
        writeln!(std::io::stderr(), "Level 1.1 NOT DECODED: {error:?}").unwrap();
        return;
    }
    let clip = Clip::decode(&bytes, LIMITS).expect("High profile Level 1.1");
    assert_timeline(&clip);
    writeln!(
        std::io::stderr(),
        "Level 1.1: 8 NV12 and PCM markers aligned"
    )
    .unwrap();
}

fn assert_timeline(clip: &Clip) {
    assert_eq!(clip.dimensions(), (128, 96), "coded frame size");
    for k in (0..8).chain([4, 2, 0]) {
        let position = clip.at(k * 6000).expect("frame boundary");
        assert_eq!(position.pcm.len(), 48000 - k * 6000, "PCM length");
        assert_eq!(position.nv12.len(), 128 * 96 * 3 / 2, "packed NV12 length");
        // Both chroma planes are constant neutral gray, even across the bar.
        assert!(
            position.nv12[128 * 96..].iter().all(|&c| c == 128),
            "non-neutral chroma at {k}/8 s"
        );
        let y = &position.nv12[128 * 48..];
        for col in 0..8 {
            assert_eq!(y[16 * col + 8] > 128, col == k, "video frame at {k}/8 s");
        }
        // Count positive crossings away from AAC transients: 2400 samples
        // span exactly 1/20 s. An endpoint crossing can land on either side.
        let cycles = position.pcm[300..2700]
            .windows(2)
            .filter(|p| p[0] < 0 && p[1] >= 0)
            .count();
        assert!(
            cycles.abs_diff(20 + k * 16) <= 1,
            "audio at {k}/8 s: {cycles}"
        );
        assert!(
            position.pcm[4000..5000]
                .iter()
                .all(|n| n.unsigned_abs() < 1024),
            "quiet half at {k}/8 s"
        );
        let at = k * 6000 + 5999;
        let interior = clip.at(at).expect("last sample of frame");
        assert_eq!(interior.nv12, position.nv12, "seek within frame");
        assert_eq!(
            interior.pcm,
            &clip.at(0).expect("start").pcm[at..],
            "PCM seek"
        );
    }
    assert!(clip.at(48000).is_none(), "seek at end");
}

/// A short last packet leaves a full decoder block, but its padding isn't audio.
#[test]
fn rejects_an_edit_that_would_play_aac_padding() {
    let mut bytes = BARS.to_vec();
    let stts = bytes.windows(4).rposition(|name| name == b"stts").unwrap();
    let last_delta = stts + 4 + 8 + 8 + 4;
    bytes[last_delta..last_delta + 4].copy_from_slice(&1u32.to_be_bytes());
    assert!(matches!(Clip::decode(&bytes, LIMITS), Err(Error::Invalid)));
}

/// Flat sample tables must not turn a fragmented movie into a successful prefix.
#[test]
fn refuses_fragmented_media_even_with_a_flat_lead_in() {
    let mut bytes = BARS.to_vec();
    bytes.extend_from_slice(b"\0\0\0\x08moof");
    let limits = Limits {
        input: bytes.len(),
        ..LIMITS
    };
    assert!(matches!(
        Clip::decode(&bytes, limits),
        Err(Error::Unsupported)
    ));
}

/// Excluded tracks must not become visible or audible just because they decode.
#[test]
fn rejects_disabled_or_non_movie_tracks() {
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
            assert!(
                matches!(Clip::decode(&bytes, LIMITS), Err(Error::Unsupported)),
                "accepted track at {header} without flag {flag}"
            );
        }
    }
}
