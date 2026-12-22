//! Original `bars.mp4`: 8 frames of 128×96 grayscale (column x/16 == frame
//! is white, others black), 8 Hz. Each 6000-sample mono period starts with
//! 3000 samples of half-scale sine at 400 + 320*frame Hz, then silence.
//! Encoded locally with libavformat, libx264 (no B frames) and AAC-LC.
#![cfg(any(target_os = "linux", target_os = "macos", windows))]
use rho_ui_media::{reserve, Clip, Error, INPUT_LIMIT};
use std::io::Write as _;
use std::sync::{mpsc, Arc, Mutex};
use std::task::{Context, Poll, Waker};
use std::time::Duration;

const BARS: &[u8] = include_bytes!("bars.mp4");
static PLAYBACK: Mutex<()> = Mutex::new(());

fn decode(bytes: &[u8]) -> Result<Arc<Clip>, Error> {
    struct Caller(mpsc::Sender<()>);
    impl std::task::Wake for Caller {
        fn wake(self: Arc<Self>) {
            let _ = self.0.send(());
        }
    }
    let mut job = std::pin::pin!(reserve()?.decode(bytes.to_vec())?);
    let (notify, wake) = mpsc::channel();
    let waker = Waker::from(Arc::new(Caller(notify)));
    let mut cx = Context::from_waker(&waker);
    loop {
        match std::future::Future::poll(job.as_mut(), &mut cx) {
            Poll::Ready(result) => return result,
            // Match the core test tripwire; decoding all local fixtures took 40 ms.
            Poll::Pending => wake
                .recv_timeout(Duration::from_secs(10))
                .unwrap_or_else(|_| {
                    panic!(
                        "no decoder completion wake in 10 s: {}",
                        rho_ui_media::progress()
                    )
                }),
        }
    }
}

/// The slot also bounds the host read and storage retained by playback.
#[test]
fn refuses_concurrent_reads_and_releases_after_rejection() {
    let _serial = PLAYBACK.lock().unwrap();
    let permit = reserve().unwrap();
    assert_eq!(reserve().unwrap_err(), Error::Busy);
    assert_eq!(
        permit.decode(vec![0; INPUT_LIMIT + 1]).unwrap_err(),
        Error::Budget {
            payload: "input bytes",
            requested: INPUT_LIMIT + 1,
            limit: INPUT_LIMIT,
        }
    );
    assert_eq!(decode(&BARS[..BARS.len() - 1]).unwrap_err(), Error::Invalid);
    let mut bytes = BARS.to_vec();
    let entry = bytes.windows(4).rposition(|name| name == b"avc1").unwrap() + 4;
    bytes[entry + 24..entry + 26].copy_from_slice(&65534u16.to_be_bytes());
    assert_eq!(
        decode(&bytes).unwrap_err(),
        Error::Budget {
            payload: "long edge pixels",
            requested: 65534,
            limit: 1920,
        }
    );
    assert!(reserve().is_ok());
}

#[test]
fn rejects_external_references_instead_of_resolving_them() {
    let _serial = PLAYBACK.lock().unwrap();
    let mut bytes = BARS.to_vec();
    let url = bytes.windows(4).position(|name| name == b"url ").unwrap();
    bytes[url + 7] = 0;
    assert_eq!(decode(&bytes).unwrap_err(), Error::Unsupported);
}

#[test]
fn system_avc_aac_timeline_or_diagnosed_missing_component() {
    let _serial = PLAYBACK.lock().unwrap();
    let clip = match decode(BARS) {
        Err(error @ Error::Unavailable(_)) => {
            writeln!(
                std::io::stderr(),
                "AVC/AAC NOT DECODED: {error:?}; verified unavailable path"
            )
            .unwrap();
            return;
        }
        result => result.expect("requires the system H.264 and AAC decoders"),
    };
    let playback = Arc::clone(&clip);
    drop(clip);
    assert_eq!(reserve().unwrap_err(), Error::Busy);
    assert_timeline(&playback);
    drop(playback);
    assert!(reserve().is_ok());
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
    let _serial = PLAYBACK.lock().unwrap();
    let mut bytes = BARS.to_vec();
    let avcc = bytes.windows(4).position(|name| name == b"avcC").unwrap() + 4;
    // Keep the record and its single SPS consistent; no picture data changes.
    for start in [avcc, avcc + 8] {
        assert_eq!(&bytes[start + 1..start + 4], &[100, 0, 9]);
        bytes[start + 3] = 11;
    }
    let clip = match decode(&bytes) {
        Err(error @ Error::Unavailable(_)) => {
            writeln!(std::io::stderr(), "Level 1.1 NOT DECODED: {error:?}").unwrap();
            return;
        }
        result => result.expect("High profile Level 1.1"),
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
    let _serial = PLAYBACK.lock().unwrap();
    let clip = match decode(include_bytes!("chroma.mp4")) {
        Err(error @ Error::Unavailable(_)) => {
            writeln!(std::io::stderr(), "Chroma NOT DECODED: {error:?}").unwrap();
            return;
        }
        result => result.unwrap(),
    };
    for frame in 0..8 {
        let uv = &clip.at(frame * 6000).unwrap().nv12[128 * 96..];
        for &[u, v] in uv.as_chunks::<2>().0 {
            assert_eq!((u > 128, v > 128), (frame % 2 == 1, frame % 2 == 0));
        }
    }
    writeln!(std::io::stderr(), "NV12: 8 red/blue chroma markers").unwrap();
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
    let _serial = PLAYBACK.lock().unwrap();
    let mut bytes = BARS.to_vec();
    let stts = bytes.windows(4).rposition(|name| name == b"stts").unwrap();
    let last_delta = stts + 4 + 8 + 8 + 4;
    bytes[last_delta..last_delta + 4].copy_from_slice(&1u32.to_be_bytes());
    assert!(matches!(decode(&bytes), Err(Error::Invalid)));
}

/// Flat sample tables must not turn a fragmented movie into a successful prefix.
#[test]
fn refuses_fragmented_media_even_with_a_flat_lead_in() {
    let _serial = PLAYBACK.lock().unwrap();
    let mut bytes = BARS.to_vec();
    bytes.extend_from_slice(b"\0\0\0\x08moof");
    assert!(matches!(decode(&bytes), Err(Error::Unsupported)));
}

/// Excluded tracks must not become visible or audible just because they decode.
#[test]
fn rejects_disabled_or_non_movie_tracks() {
    let _serial = PLAYBACK.lock().unwrap();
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
                matches!(decode(&bytes), Err(Error::Unsupported)),
                "accepted track at {header} without flag {flag}"
            );
        }
    }
}
