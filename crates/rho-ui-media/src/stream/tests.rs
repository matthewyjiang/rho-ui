use super::*;
use crate::audio::{Playback, State};
use crate::supervisor::Decode;
use crate::test_decoder::{self, STUCK};
use crate::timeline;
use crate::{Clip, Sound};
use std::sync::mpsc;

/// What goes wrong with one packet.
#[derive(Clone, Copy, Debug)]
enum Trouble {
    Fails,
    FailsOnce,
    Loses,
    Repeats,
    Panics,
}

/// Gives each picture at its place in the order they are shown, as most
/// decoders do. A picture is one byte, its place.
struct Fake {
    fed: Arc<Mutex<Vec<usize>>>,
    trouble: Option<(usize, Trouble)>,
    /// Feeding more than the first packet waits until the test drops this.
    gate: Option<mpsc::Receiver<()>>,
    waiting: Vec<usize>,
    turn: usize,
    given: usize,
    ended: bool,
}

impl Decoder for Fake {
    fn feed(&mut self, packet: Option<(&[u8], usize)>) -> Result<(), Error> {
        let Some((bytes, place)) = packet else {
            self.ended = true;
            return Ok(());
        };
        let packet = usize::from(bytes[0]);
        self.fed.lock().unwrap().push(packet);
        if packet > 0 {
            if let Some(gate) = &self.gate {
                gate.recv_timeout(STUCK).unwrap_err();
            }
        }
        self.turn = self.turn.min(place);
        self.waiting.push(place);
        let Some((at, trouble)) = self.trouble else {
            return Ok(());
        };
        if at != packet {
            return Ok(());
        }
        match trouble {
            Trouble::Fails => return Err(Error::Decode(9)),
            Trouble::FailsOnce => {
                self.trouble = None;
                return Err(Error::Decode(9));
            }
            Trouble::Loses => self.turn += usize::from(self.waiting.pop() == Some(self.turn)),
            Trouble::Repeats => self.waiting.push(place),
            Trouble::Panics => give_up(),
        }
        Ok(())
    }

    fn next(&mut self) -> Result<Next, Error> {
        let Some(at) = self.waiting.iter().position(|&place| place <= self.turn) else {
            return Ok(if self.ended {
                Next::Ended
            } else {
                Next::Hungry
            });
        };
        self.given = self.waiting.swap_remove(at);
        self.turn = self.turn.max(self.given + 1);
        Ok(Next::Picture(self.given))
    }

    fn copy(&mut self) -> Result<Vec<u8>, Error> {
        Ok(vec![u8::try_from(self.given).unwrap()])
    }

    fn restart(&mut self) -> Result<(), Error> {
        self.waiting.clear();
        self.turn = usize::MAX;
        self.ended = false;
        Ok(())
    }
}

fn give_up() {
    panic!("a decoder that panics");
}

const EVERY: usize = 800;

/// A clip from a [`Fake`], with the packets that were fed. A keyframe comes
/// every `group` packets, and each picture lasts [`EVERY`] samples. After each
/// keyframe the third of three pictures is stored first, as with B-frames.
fn clip(
    count: usize,
    group: usize,
    trouble: Option<(usize, Trouble)>,
    gate: Option<mpsc::Receiver<()>>,
) -> (Arc<Clip>, Arc<Mutex<Vec<usize>>>) {
    let fed = Arc::default();
    let log = Arc::clone(&fed);
    let permit = crate::reserve().unwrap();
    let job = Decode::start(move |closed, ready| {
        let _permit = permit;
        let place = |packet: usize| match packet % group {
            0 => packet,
            n if n % 3 == 1 => packet + 2,
            _ => packet - 1,
        };
        let pictures: Vec<_> = (0..count)
            .map(|packet| timeline::Picture {
                time: i64::try_from(place(packet)).unwrap(),
                duration: 1,
            })
            .collect();
        let timeline = Timeline::new(&pictures, 60, None).unwrap();
        let bytes: Vec<_> = (0..count).map(|n| [u8::try_from(n).unwrap()]).collect();
        let packets: Vec<&[u8]> = bytes.iter().map(|b| &b[..]).collect();
        let keys: Vec<_> = (0..count).step_by(group).collect();
        let stream = Arc::new(Stream::new(Arc::clone(closed)));
        let pcm = (0..count * EVERY).map(|n| i16::try_from(n % 30_000).unwrap());
        let mut clip = Clip::still(pcm.collect(), Sound::Recorded);
        clip.stream = Arc::clone(&stream);
        clip.starts.clone_from(&timeline.starts);
        let plan = Plan {
            packets: &packets,
            keys: &keys,
            timeline: &timeline,
        };
        let fake = Fake {
            fed: log,
            trouble,
            gate,
            waiting: Vec::new(),
            turn: 0,
            given: 0,
            ended: false,
        };
        stream.serve(&plan, || Ok(fake), || ready(clip))
    })
    .unwrap();
    (test_decoder::settle(STUCK, job).unwrap(), fed)
}

fn number(clip: &Clip, index: usize) -> u8 {
    test_decoder::picture(clip, index * EVERY).nv12[0]
}

/// Sound comes first: a decoder that can't keep up shows fewer pictures, and
/// goes on from the last keyframe that is due.
#[test]
fn a_decoder_that_falls_behind_costs_no_sound() {
    let _slot = test_decoder::serial();
    let (go, gate) = mpsc::channel();
    let (clip, fed) = clip(30, 10, None, Some(gate));
    let heard = Arc::new(Mutex::new(Vec::new()));
    let samples = Arc::clone(&heard);
    let player = Playback::offline(Arc::clone(&clip), move |first, pcm| {
        samples
            .lock()
            .unwrap()
            .extend((first..).zip(pcm.iter().copied()));
    })
    .unwrap();
    crate::audio::wait(&player, State::Ended);
    assert!(heard
        .lock()
        .unwrap()
        .iter()
        .copied()
        .eq(clip.pcm().iter().copied().enumerate()));

    let late = clip.at(0, 29 * EVERY).unwrap().expect("the first picture");
    assert_eq!(late.index, 0);
    drop(go);
    assert_eq!(number(&clip, 29), 29);
    let expected: Vec<_> = [0, 1].into_iter().chain(20..30).collect();
    assert_eq!(*fed.lock().unwrap(), expected);
}

/// Whatever was asked for before, the picture for the clip's place comes, and
/// no more than a few are held.
#[test]
fn a_jump_shows_the_picture_at_its_target() {
    let _slot = test_decoder::serial();
    let (clip, fed) = clip(124, 31, None, None);
    // Plays into the second group, then: ahead past a keyframe, back in the
    // group, back before it, ahead in it, to the end and to the start.
    let jumps = [(80, 97), (75, 97), (35, 97), (50, 97), (123, 123), (0, 123)];
    for (index, furthest) in (0..40).map(|n| (n, 59)).chain(jumps) {
        assert_eq!(number(&clip, index), u8::try_from(index).unwrap());
        assert!(
            clip.stream.lock().ring.len() <= AHEAD + 5,
            "held for {index}"
        );
        let fed = fed.lock().unwrap().iter().copied().max();
        assert!(fed <= Some(furthest), "decoded up to {fed:?} for {index}");
    }
    // None of them can be shown for the next jump.
    for index in [80, 3, 40] {
        clip.at(index * EVERY, index * EVERY).unwrap();
    }
    assert_eq!(number(&clip, 5), 5);
}

/// A fault after the clip started stops it. A decoder that is lost, as in a
/// sleep, is not one.
#[test]
fn a_late_fault_reaches_the_player() {
    let _slot = test_decoder::serial();
    // Where it comes, and where the clip stands.
    for (packet, trouble, due, expected) in [
        (5, Trouble::Fails, 0, Err(Error::Decode(9))),
        (5, Trouble::FailsOnce, 9, Ok(9)),
        (5, Trouble::Loses, 0, Err(WRONG)),
        (120, Trouble::Loses, 110, Err(WRONG)),
        (5, Trouble::Repeats, 0, Err(WRONG)),
        (5, Trouble::Panics, 0, Err(Error::Worker)),
    ] {
        let (clip, _) = clip(124, 31, Some((packet, trouble)), None);
        let result = match expected {
            Ok(_) => Ok(number(&clip, due)),
            Err(_) => Err(test_decoder::soon("no fault", || {
                clip.at(0, due * EVERY).err()
            })),
        };
        assert_eq!(result, expected, "{trouble:?}");
        assert!(clip.stream.lock().ring.len() <= HELD + 1, "{trouble:?}");
        assert_eq!(crate::reserve().unwrap_err(), Error::Busy, "{trouble:?}");
        drop(clip);
        test_decoder::released();
    }
}
