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
    trouble: Vec<(usize, Trouble)>,
    /// Each packet but the first waits for a word from the test, until it
    /// drops this.
    gate: Option<mpsc::Receiver<()>>,
    waiting: Vec<usize>,
    turn: usize,
    given: usize,
    ended: bool,
}

impl Decoder for Fake {
    fn feed(&mut self, packet: Option<(&[u8], usize)>) -> Result<(), Error> {
        crate::progress::enter("video", "feed"); // No longer at rest.
        let Some((bytes, place)) = packet else {
            self.ended = true;
            return Ok(());
        };
        let packet = usize::from(bytes[0]);
        self.fed.lock().unwrap().push(packet);
        if packet > 0 {
            if let Some(gate) = &self.gate {
                wait_word(gate);
            }
        }
        self.turn = self.turn.min(place);
        self.waiting.push(place);
        let Some(at) = self.trouble.iter().position(|&(at, _)| at == packet) else {
            return Ok(());
        };
        match self.trouble[at].1 {
            Trouble::Fails => return Err(Error::Decode(9)),
            Trouble::FailsOnce => {
                self.trouble.swap_remove(at);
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

fn wait_word(gate: &mpsc::Receiver<()>) {
    let word = gate.recv_timeout(STUCK);
    assert_ne!(word, Err(mpsc::RecvTimeoutError::Timeout));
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
    trouble: &[(usize, Trouble)],
    gate: Option<mpsc::Receiver<()>>,
) -> (Arc<Clip>, Fed) {
    let place = move |packet: usize| match packet % group {
        0 => packet,
        n if n % 3 == 1 => packet + 2,
        _ => packet - 1,
    };
    stored(count, group, place, trouble, gate)
}

type Fed = Arc<Mutex<Vec<usize>>>;

/// [`clip`], with the pictures' places by packet.
fn stored(
    count: usize,
    group: usize,
    place: impl Fn(usize) -> usize + Send + 'static,
    trouble: &[(usize, Trouble)],
    gate: Option<mpsc::Receiver<()>>,
) -> (Arc<Clip>, Fed) {
    let trouble = trouble.to_vec();
    let fed = Arc::default();
    let log = Arc::clone(&fed);
    let permit = crate::reserve().unwrap();
    let job = Decode::start(move |closed, ready| {
        let _permit = permit;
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

fn wait_fed(fed: &Fed, count: usize) {
    test_decoder::soon("not fed", || {
        (fed.lock().unwrap().len() == count).then_some(())
    });
}

/// Returns once all that is wanted is ready.
fn wait_rest() {
    test_decoder::soon("it never rests", || {
        crate::progress().starts_with("in clip rest").then_some(())
    });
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
    let (clip, fed) = clip(30, 10, &[], Some(gate));
    wait_fed(&fed, 2);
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

/// Without another keyframe to go on from, what is on the way there is shown
/// now and then.
#[test]
fn a_late_picture_shows_after_a_while() {
    let _slot = test_decoder::serial();
    let (go, gate) = mpsc::channel();
    let (clip, _) = clip(30, 30, &[], Some(gate));
    // Takes half a second, twice as long as a late one has to wait.
    let player = Playback::offline(Arc::clone(&clip), |_, _| {}).unwrap();
    clip.at(0, 29 * EVERY).unwrap();
    crate::audio::wait(&player, State::Ended);
    for _ in 0..2 {
        go.send(()).unwrap();
    }
    test_decoder::soon("no late picture", || {
        let late = clip.at(0, 29 * EVERY).unwrap()?;
        (late.index == 1).then_some(())
    });
}

/// With a keyframe everywhere, a decoder that skips to each one that is due
/// has never decoded it in time.
#[test]
fn skipping_ahead_still_shows_something() {
    let _slot = test_decoder::serial();
    let (go, gate) = mpsc::channel();
    let (clip, fed) = clip(30, 1, &[], Some(gate));
    wait_fed(&fed, 2);
    for (due, count) in [(5, 3), (8, 4)] {
        clip.at(0, due * EVERY).unwrap();
        go.send(()).unwrap();
        wait_fed(&fed, count);
    }
    assert_eq!(*fed.lock().unwrap(), [0, 1, 5, 8]);
    let shown = clip.at(0, 8 * EVERY).unwrap().expect("a late picture");
    assert_eq!(shown.index, 5);
}

/// As in joined recordings, the second keyframe's pictures come before the
/// first one's.
#[test]
fn pictures_stored_before_an_earlier_keyframe_are_found() {
    let _slot = test_decoder::serial();
    let swapped = |packet| (packet + 5) % 10;
    let (clip, _) = stored(10, 5, swapped, &[], None);
    for index in [0, 5, 0, 9, 3] {
        assert_eq!(number(&clip, index), u8::try_from(index).unwrap());
        wait_rest();
    }
}

/// What is ready for a place stays while the decoder is on its way to another.
/// It then has to go back for what comes after that.
#[test]
fn a_jump_that_is_taken_back_leaves_no_gap() {
    let _slot = test_decoder::serial();
    let (go, gate) = mpsc::channel();
    let (clip, fed) = clip(124, 124, &[], Some(gate));
    // All that is wanted for the first picture, then ten more.
    for _ in 0..17 {
        go.send(()).unwrap();
    }
    wait_rest();
    clip.at(123 * EVERY, 123 * EVERY).unwrap();
    for _ in 0..10 {
        go.send(()).unwrap();
    }
    wait_fed(&fed, 29);
    clip.at(0, 0).unwrap();
    clip.at(0, EVERY).unwrap();
    go.send(()).unwrap();
    // The last of them, and from the start again as far as the next word.
    wait_fed(&fed, 31);
    let ready = clip.at(0, EVERY).unwrap().expect("still ready");
    assert_eq!(ready.index, 1);
    drop(go);
    for index in 1..10 {
        assert_eq!(number(&clip, index), u8::try_from(index).unwrap());
    }
    assert_eq!(fed.lock().unwrap().iter().max(), Some(&28));
}

/// Whatever was asked for before, the picture for the clip's place comes, and
/// none from before a jump.
#[test]
fn a_jump_shows_the_picture_at_its_target() {
    let _slot = test_decoder::serial();
    let (clip, fed) = clip(124, 31, &[], None);
    // Plays into the second group, then: ahead past a keyframe, back in the
    // group, back before it, ahead in it, to the end and to the start.
    let jumps = [(80, 97), (75, 97), (35, 97), (50, 97), (123, 123), (0, 123)];
    for (index, furthest) in (0..40).map(|n| (n, 59)).chain(jumps) {
        let early = clip.at(index * EVERY, index * EVERY).unwrap();
        assert!(early.is_none_or(|early| early.index == index));
        assert_eq!(number(&clip, index), u8::try_from(index).unwrap());
        let fed = fed.lock().unwrap().iter().copied().max();
        assert!(fed <= Some(furthest), "decoded up to {fed:?} for {index}");
    }
    for index in [80, 3, 40] {
        clip.at(index * EVERY, index * EVERY).unwrap();
    }
    assert_eq!(number(&clip, 5), 5);
}

/// Each time it goes on, also when it is lost at an earlier place than before.
#[test]
fn a_decoder_can_be_lost_again() {
    let _slot = test_decoder::serial();
    let lost = [(120, Trouble::FailsOnce), (60, Trouble::FailsOnce)];
    let (clip, _) = clip(124, 31, &lost, None);
    for index in [118, 0, 55, 100] {
        assert_eq!(number(&clip, index), u8::try_from(index).unwrap());
        wait_rest();
    }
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
        (5, Trouble::Loses, 0, Err(MISSING)),
        (120, Trouble::Loses, 110, Err(MISSING)),
        (5, Trouble::Repeats, 0, Err(UNEXPECTED)),
        (5, Trouble::Panics, 0, Err(Error::Worker)),
    ] {
        let (clip, _) = clip(124, 31, &[(packet, trouble)], None);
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
