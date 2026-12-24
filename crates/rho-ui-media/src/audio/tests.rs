use super::*;
use crate::test_decoder;
use std::io::Write as _;
use std::sync::mpsc;

// Same hang tripwire as the supervisor tests, not an audio timing assertion.
const WAIT: Duration = Duration::from_secs(10);

fn wait(player: &Playback, state: State) -> usize {
    let (control, _) = player
        .0
        .observed
        .wait_timeout_while(player.0.lock(), WAIT, |c| {
            c.snapshot.state != state
                && !matches!(c.snapshot.state, State::Failed(_) | State::Closed)
        })
        .unwrap();
    let snapshot = control.snapshot;
    drop(control);
    assert_eq!(snapshot.state, state);
    snapshot.sample
}

/// Removing the sound track must leave a seekable picture timeline that can
/// finish and restart without opening system output.
#[test]
fn silent_video_plays_without_a_device() {
    let _slot = test_decoder::started();
    let mut bytes = test_decoder::BARS.to_vec();
    // The second track is AAC. Keep its space so chunk offsets stay valid.
    let audio = bytes.windows(4).rposition(|name| name == b"trak").unwrap();
    bytes[audio..audio + 4].copy_from_slice(b"free");
    let clip = match test_decoder::decode(&bytes) {
        Err(error @ crate::Error::Unavailable(crate::Component::Aac)) => panic!("{error}"),
        Err(error @ crate::Error::Unavailable(_)) if !test_decoder::required() => {
            writeln!(std::io::stderr(), "Silent AVC NOT DECODED: {error}").unwrap();
            return;
        }
        result => result.unwrap(),
    };
    assert!(matches!(clip.sound, crate::Sound::Silent));
    assert!(clip.at(0).unwrap().pcm.iter().all(|&sample| sample == 0));
    assert_ne!(clip.at(0).unwrap().nv12, clip.at(47_999).unwrap().nv12);
    assert!(clip.at(48_000).is_none());
    let player = Playback::play(clip).unwrap();
    player.pause();
    player.seek(42_137);
    assert_eq!(wait(&player, State::Paused), 42_137);
    player.resume();
    assert_eq!(wait(&player, State::Ended), 48_000);
    player.replay();
    assert_eq!(wait(&player, State::Ended), 48_000);
    player.close();
    assert_eq!(wait(&player, State::Closed), 48_000);
    writeln!(
        std::io::stderr(),
        "Silent AVC: seek, resume, replay and close verified"
    )
    .unwrap();
}

#[test]
fn supervised_pcm_reaches_the_offline_endpoint_in_order_through_seek_and_replay() {
    let _slot = test_decoder::started();
    let Some(clip) = test_decoder::decoded(test_decoder::BARS) else {
        return;
    };
    let capture = Arc::new(Mutex::new(Vec::new()));
    let samples = Arc::clone(&capture);
    let player = Playback::offline(Arc::clone(&clip), move |first, pcm| {
        samples
            .lock()
            .unwrap()
            .extend((first..).zip(pcm.iter().copied()));
    })
    .unwrap();
    assert_eq!(wait(&player, State::Ended), 48_000);
    player.seek(42_137);
    assert_eq!(wait(&player, State::Paused), 42_137);
    player.resume();
    assert_eq!(wait(&player, State::Ended), 48_000);
    player.replay();
    assert_eq!(wait(&player, State::Ended), 48_000);
    let captured = capture.lock().unwrap();
    assert!(captured.iter().copied().eq((0..48_000)
        .chain(42_137..48_000)
        .chain(0..48_000)
        .map(|i| (i, clip.pcm[i]))));
    drop(captured);
    drop(clip);
    assert_eq!(crate::reserve().unwrap_err(), crate::Error::Busy);
    player.close();
    assert_eq!(wait(&player, State::Closed), 48_000);
    assert!(crate::reserve().is_ok());
    writeln!(
        std::io::stderr(),
        "Offline AVC/AAC: 48000 samples, seek 42137, replay and retirement verified"
    )
    .unwrap();
}

// FFmpeg 4.4.2-0ubuntu0.22.04.1: eight 24 fps frames, the last white, and a
// 1 kHz tone. The picture edit is 334 ms and the audio edit is 333 ms.
// ffmpeg -loglevel error -f lavfi -i "color=black:s=128x96:r=24:d=0.333333,drawbox=color=white:t=fill:enable=gte(n\,7)" -f lavfi -i sine=frequency=1000:sample_rate=48000:duration=0.333333 -c:v libx264 -bf 0 -c:a aac -b:a 48k rounded.mp4
#[test]
fn playback_follows_the_longer_track_through_seek_and_replay() {
    let _slot = test_decoder::started();
    let bytes = include_bytes!("../../tests/rounded.mp4");
    let Some(clip) = test_decoder::decoded(bytes) else {
        return;
    };
    // The audio edit rounds down to 15,984 samples, but the last packet
    // carries the tone through sample 15,999.
    let tail = clip.at(15_984).unwrap().pcm;
    assert!(tail.iter().any(|s| s.unsigned_abs() > 512));
    drop(clip);

    // Shorten the last AAC packet. The decoder still emits a full block
    // containing the tone, but none of its padding may reach playback.
    let mut short = bytes.to_vec();
    let last = bytes.windows(4).rposition(|tag| tag == b"stts").unwrap() + 24;
    short[last..last + 4].copy_from_slice(&64_u32.to_be_bytes());
    let clip = test_decoder::decode(&short).unwrap();
    assert_eq!(clip.at(15_424).unwrap().pcm, &[0; 576]);
    assert!(clip.at(15_999).unwrap().nv12[0] > 220);
    drop(clip);

    // Double the picture rate. The last white frame now starts at 7,000
    // and stays on screen through the second half of the tone.
    let mut fast = bytes.to_vec();
    let first = |name: &[u8]| bytes.windows(4).position(|tag| tag == name).unwrap();
    let scale = first(b"mdhd") + 16;
    let edit = first(b"elst") + 12;
    fast[scale..scale + 4].copy_from_slice(&24_576_u32.to_be_bytes());
    fast[edit..edit + 4].copy_from_slice(&167_u32.to_be_bytes());
    let clip = test_decoder::decode(&fast).unwrap();
    assert!(clip.at(6_999).unwrap().nv12[0] < 30);
    let white = clip.at(7_000).unwrap().nv12;
    assert!(white[0] > 220);
    assert!(std::ptr::eq(white, clip.at(15_999).unwrap().nv12));
    assert!(clip.at(16_000).is_none());
    let tail = clip.at(15_520).unwrap().pcm;
    let cycles = tail.windows(2).filter(|p| p[0] < 0 && p[1] >= 0).count();
    assert!(cycles.abs_diff(10) <= 1, "last 10 ms: {cycles} cycles");
    let player = Playback::offline(clip, |_, _| {}).unwrap();
    assert_eq!(wait(&player, State::Ended), 16_000);
    player.seek(15_999);
    assert_eq!(wait(&player, State::Paused), 15_999);
    player.resume();
    assert_eq!(wait(&player, State::Ended), 16_000);
    player.replay();
    assert_eq!(wait(&player, State::Ended), 16_000);
    player.close();
    assert_eq!(wait(&player, State::Closed), 16_000);
}

/// Hold accepted data behind a device fence: neither a write nor a close
/// request may publish playback or let a new read race pending samples.
#[test]
fn pause_and_close_wait_for_presentation_and_device_loss_is_terminal() {
    struct Device {
        write: mpsc::Sender<Option<Vec<i16>>>,
        clock: mpsc::Receiver<Result<usize, AudioError>>,
    }
    impl Output for Device {
        fn step(&mut self, offer: Option<&[i16]>) -> Result<(usize, usize), AudioError> {
            let samples = offer.unwrap_or_default();
            let n = samples.len().min(2);
            self.write.send(offer.map(|s| s[..n].to_vec())).unwrap();
            Ok((n, self.clock.recv_timeout(WAIT).unwrap()?))
        }
    }
    let _slot = test_decoder::serial();
    let clip = Arc::new(Clip {
        video: vec![0; 6],
        pcm: vec![1, 2, 3, 4],
        sound: crate::Sound::Recorded,
        width: 2,
        height: 2,
        turn: crate::turn::Turn::default(),
        starts: vec![0],
        _permit: crate::reserve().unwrap(),
    });
    let (send, opens) = mpsc::channel();
    let player = Playback::start(Arc::clone(&clip), move |_| {
        let (write, writes) = mpsc::channel();
        let (advance, clock) = mpsc::channel();
        send.send((writes, advance)).unwrap();
        Ok(Device { write, clock })
    })
    .unwrap();
    assert_eq!(
        Playback::offline(Arc::clone(&clip), |_, _| {}).unwrap_err(),
        AudioError::Busy
    );
    let (writes, advance) = opens.recv_timeout(WAIT).unwrap();
    assert_eq!(writes.recv_timeout(WAIT).unwrap(), Some(vec![1, 2]));
    player.pause();
    advance.send(Ok(0)).unwrap();
    assert_eq!(writes.recv_timeout(WAIT).unwrap(), None);
    assert_eq!(
        player.snapshot(),
        Snapshot {
            state: State::Preparing,
            sample: 0
        }
    );
    advance.send(Ok(2)).unwrap();
    assert_eq!(wait(&player, State::Paused), 2);
    player.resume();
    let (writes, advance) = opens.recv_timeout(WAIT).unwrap();
    assert_eq!(writes.recv_timeout(WAIT).unwrap(), Some(vec![3, 4]));
    player.seek(1);
    advance.send(Ok(1)).unwrap();
    assert_eq!(writes.recv_timeout(WAIT).unwrap(), None);
    assert_eq!(player.snapshot().sample, 3);
    advance.send(Ok(2)).unwrap();
    let (writes, advance) = opens.recv_timeout(WAIT).unwrap();
    assert_eq!(writes.recv_timeout(WAIT).unwrap(), Some(vec![2, 3]));
    player.pause();
    player.resume();
    advance.send(Ok(0)).unwrap();
    assert_eq!(writes.recv_timeout(WAIT).unwrap(), None);
    advance.send(Ok(2)).unwrap();
    let (writes, advance) = opens.recv_timeout(WAIT).unwrap();
    assert_eq!(writes.recv_timeout(WAIT).unwrap(), Some(vec![4]));
    assert_eq!(player.snapshot().state, State::Preparing);
    drop(clip);
    player.close();
    advance.send(Ok(0)).unwrap();
    assert_eq!(writes.recv_timeout(WAIT).unwrap(), None);
    assert_eq!(crate::reserve().unwrap_err(), crate::Error::Busy);
    advance.send(Err(AudioError::Interrupted)).unwrap();
    assert_eq!(wait(&player, State::Failed(AudioError::Interrupted)), 3);
    assert!(crate::reserve().is_ok());
}

/// The full window must stop admission until presentation advances, and a
/// failed teardown must not be reported as a successful end.
#[test]
fn a_full_queue_waits_for_presentation_and_retirement_before_reopening() {
    struct Full(usize, mpsc::Sender<()>, mpsc::Receiver<()>);
    impl Output for Full {
        fn step(&mut self, offer: Option<&[i16]>) -> Result<(usize, usize), AudioError> {
            self.0 += 1;
            match (self.0, offer.map(<[i16]>::len)) {
                (1, Some(AHEAD)) => Ok((AHEAD, 0)),
                (2, Some(0)) => Ok((0, AHEAD)),
                (3, Some(1)) => Ok((1, AHEAD + 1)),
                _ => Err(AudioError::Worker),
            }
        }
        fn retire(self) -> Result<(), AudioError> {
            self.1.send(()).unwrap();
            self.2.recv_timeout(WAIT).unwrap();
            Err(AudioError::Interrupted)
        }
    }
    let _slot = test_decoder::serial();
    let clip = Arc::new(Clip {
        video: vec![0; 6],
        pcm: vec![0; AHEAD + 1],
        sound: crate::Sound::Recorded,
        width: 2,
        height: 2,
        turn: crate::turn::Turn::default(),
        starts: vec![0],
        _permit: crate::reserve().unwrap(),
    });
    let (entered, retiring) = mpsc::channel();
    let (release, held) = mpsc::channel();
    let mut device = Some(Full(0, entered, held));
    let player = Playback::start(clip, move |_| device.take().ok_or(AudioError::Worker)).unwrap();
    retiring.recv_timeout(WAIT).unwrap();
    assert!(
        player.0.control.try_lock().is_ok(),
        "device held the control lock"
    );
    assert_eq!(player.snapshot().sample, AHEAD + 1);
    player.seek(0);
    release.send(()).unwrap();
    assert_eq!(
        wait(&player, State::Failed(AudioError::Interrupted)),
        AHEAD + 1
    );
    assert!(crate::reserve().is_ok());
}
