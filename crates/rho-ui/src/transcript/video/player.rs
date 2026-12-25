//! Reads a clip whole, then presents the newest decoded picture for the sound
//! output's played-through sample.

use super::{
    bar::{self, Now, Stage},
    Command, Failure, File, Viewer,
};
use crate::folders::{self, NoHost, ReadError};
use gpui_kit::{
    img, App, BackgroundExecutor, Context, IntoElement as _, RenderImage, SharedString,
    Styled as _, StyledImage as _, Window,
};
use rho_ui_core::HostFile;
use rho_ui_media::{
    audio::{AudioError, Playback, State},
    reserve, Clip, Component, Error, Payload, Permit, Picture, Refusal, INPUT_LIMIT,
};
use std::sync::Arc;
use std::time::Duration;

/// A clip, and its first picture.
type Loaded = (Arc<Clip>, Shown);

pub(super) struct Shown {
    image: Arc<RenderImage>,
    index: usize,
    /// How many pixels either way it was made for. They change with the screen
    /// and the text size.
    side: usize,
}

/// Reserves the one presentation slot, before anything is read.
pub(super) fn claim() -> Result<Permit, Failure> {
    reserve().map_err(message)
}

/// Reads and decodes `file`, for a picture of at most `side` pixels either
/// way. Dropping this cancels both.
pub(super) async fn load(
    permit: Permit,
    file: File,
    side: usize,
    executor: &BackgroundExecutor,
) -> Result<Loaded, Failure> {
    let bytes = match folders::read_file(file.host, &file.folder, &file.path, INPUT_LIMIT).await {
        Ok(HostFile::Bytes(bytes)) => bytes,
        Ok(HostFile::Gone) => return Err(Failure::Missing),
        Ok(HostFile::TooLarge) => {
            let text = over(Payload::Input, INPUT_LIMIT + 1, INPUT_LIMIT);
            return Err(Failure::Refused(text.into()));
        }
        Err(why @ ReadError::NoHost(NoHost::Older { .. })) => {
            return Err(Failure::Other(why.to_string().into()))
        }
        Err(_) => {
            return Err(Failure::Other(
                "Couldn’t read this file on the session’s machine.".into(),
            ))
        }
    };
    let clip = permit
        .decode(bytes)
        .map_err(message)?
        .await
        .map_err(message)?;
    let first = clip.at(0, 0).map_err(message)?;
    let first = first.expect("the first picture stays until the clip moves");
    let first = frame(&clip, first, side, executor).await;
    Ok((clip, first))
}

/// What to install, where that helps. The next Play finds it.
fn lacking(component: Component) -> &'static str {
    match component {
        Component::Ffmpeg => {
            "Videos need FFmpeg’s libraries, version 4 to 9, on this computer. Install FFmpeg, then play again."
        }
        Component::H264 if cfg!(target_os = "linux") => {
            "This computer’s FFmpeg can’t decode H.264. Install OpenH264 or an FFmpeg with H.264, then play again."
        }
        Component::Aac if cfg!(target_os = "linux") => {
            "This computer’s FFmpeg can’t decode AAC. Install an FFmpeg with AAC, then play again."
        }
        Component::Adapter | Component::H264 | Component::Aac | Component::MediaFoundation => {
            "Video playback is unavailable on this system."
        }
    }
}

fn message(error: Error) -> Failure {
    let decode_failure = |reason: &str| {
        use std::io::Write as _;
        let _ = writeln!(
            std::io::stderr(),
            "rho-ui: couldn’t decode video: {error:?}"
        );
        format!("Couldn’t decode this video ({reason}).").into()
    };
    Failure::Refused(match error {
        Error::Unavailable(component) => return Failure::Unavailable(lacking(component).into()),
        Error::Busy | Error::Cancelled => return Failure::Other(error.to_string().into()),
        Error::Unsupported(why) => refusal(why),
        Error::Budget {
            payload,
            requested,
            limit,
        } => over(payload, requested, limit).into(),
        Error::Invalid => "Invalid or incomplete MP4.".into(),
        Error::Output { stage, .. } => decode_failure(stage),
        Error::Decode(code) => decode_failure(&format!("error {code}")),
        Error::Pictures(why) => decode_failure(why),
        Error::Worker => decode_failure(&error.to_string()),
        Error::Allocation => error.to_string().into(),
    })
}

/// Only the reason: the button beside it says what to do.
fn refusal(why: Refusal) -> SharedString {
    match why {
        Refusal::Container => "Only MP4 video can be played here.",
        Refusal::Fragmented => "Fragmented MP4 video can’t be played here.",
        Refusal::Codec(Some(name)) => {
            return format!("{name} video can’t be played here.").into();
        }
        Refusal::Codec(None) => "This video’s codec can’t be played here.",
        Refusal::Size(width, height) => {
            return format!("This video is {width}×{height}. The limit is 1920×1080.").into();
        }
        Refusal::Color => "Only video with 8-bit 4:2:0 color can be played here.",
        Refusal::Interlaced => "Interlaced video can’t be played here.",
        Refusal::Changes => "Video that changes its format midway can’t be played here.",
        Refusal::NoStart => "This video has no keyframe to start from.",
        Refusal::Cuts => "This video’s edits can’t be played here.",
        Refusal::NoPicture => "This file has no picture.",
        Refusal::Tracks => "Video with extra or disabled tracks can’t be played here.",
        Refusal::Sound(Some(name)) => {
            return format!("{name} sound can’t be played here.").into();
        }
        Refusal::Sound(None) => {
            "Only AAC-LC sound in mono or stereo, up to 48 kHz, can be played here."
        }
        Refusal::SoundTiming => "This video’s sound timing can’t be played here.",
        Refusal::Layout => "This MP4’s layout can’t be played here.",
    }
    .into()
}

fn over(payload: Payload, requested: usize, limit: usize) -> String {
    const MIB: usize = 1 << 20;
    match payload {
        Payload::Input => format!("Video exceeds the {} MiB file limit.", limit / MIB),
        Payload::Pictures => {
            format!("This video has {requested} pictures. The limit is {limit}.")
        }
        Payload::Length => format!(
            "This video lasts {} seconds. The limit is {}.",
            requested.div_ceil(48_000),
            limit / 48_000
        ),
    }
}

pub(super) struct Player {
    clip: Arc<Clip>,
    output: Playback,
    shown: Shown,
    /// Where the clip last jumped to, in samples. The picture stands until
    /// there is one from there on.
    from: usize,
    /// The output has yet to follow that jump. Until then the clip stands
    /// there, also for the next step of a key that is held.
    sought: bool,
    pending: bool,
    seek: u64,
}

impl Player {
    pub(super) fn new(
        (clip, shown): Loaded,
        _: &Window,
        _: &mut Context<'_, Viewer>,
    ) -> Result<Self, Failure> {
        #[cfg(not(test))]
        let output = Playback::play(Arc::clone(&clip));
        #[cfg(test)]
        let output = Playback::offline(Arc::clone(&clip), |_, _| {});
        let output = output.map_err(|e| Failure::Other(e.to_string().into()))?;
        Ok(Self {
            clip,
            output,
            shown,
            from: 0,
            sought: false,
            pending: false,
            seek: 0,
        })
    }

    /// How long the clip is, in milliseconds.
    pub(super) fn length(&self) -> f32 {
        milliseconds(self.clip.pcm().len())
    }

    pub(super) fn control(&mut self, command: Command) {
        match command {
            Command::Pause => self.output.pause(),
            Command::Resume => self.output.resume(),
            Command::Replay => {
                self.jump(0);
                self.output.replay();
            }
            Command::Seek(at) => {
                let sample = sample_at(at);
                self.jump(sample);
                self.output.seek(sample);
            }
        }
    }

    fn jump(&mut self, sample: usize) {
        self.seek += 1;
        self.from = sample.min(self.clip.pcm().len());
        self.sought = true;
    }

    pub(super) fn close(self, cx: &mut App) {
        self.output.close();
        cx.drop_image(self.shown.image, None);
        let output = self.output;
        cx.spawn(async move |cx| {
            while !matches!(output.snapshot().state, State::Closed | State::Failed(_)) {
                cx.background_executor()
                    .timer(Duration::from_secs_f64(1. / 60.))
                    .await;
            }
        })
        .detach();
    }

    /// Pauses it if it plays or is about to; whether it did.
    pub(super) fn pause(&self) -> bool {
        let plays = matches!(
            self.output.snapshot().state,
            State::Playing | State::Preparing
        );
        if plays {
            self.output.pause();
        }
        plays
    }

    /// Whether the picture for `sample` is the one shown.
    fn update_picture(
        &mut self,
        sample: usize,
        generation: u64,
        w: &Window,
        cx: &mut Context<'_, Viewer>,
    ) -> Result<bool, Failure> {
        let Some(picture) = self.clip.at(self.from, sample).map_err(message)? else {
            return Ok(false);
        };
        let index = picture.index;
        let side = bar::side(w);
        if (index, side) == (self.shown.index, self.shown.side) {
            return Ok(index == self.clip.index(sample));
        }
        if !self.pending {
            let render = frame(&self.clip, picture, side, cx.background_executor());
            self.pending = true;
            let seek = self.seek;
            cx.spawn_in(w, async move |view, cx| {
                let shown = render.await;
                let _ = view.update_in(cx, |view, w, cx| {
                    if !view.valid(generation, cx) {
                        return;
                    }
                    let super::State::Showing(player, _) = &mut view.state else {
                        return;
                    };
                    player.pending = false;
                    // A slow conversion still advances a playing movie. A seek
                    // retires work for the previous position, even on replay.
                    if player.seek == seek {
                        let old = std::mem::replace(&mut player.shown, shown);
                        w.on_next_frame(move |w, _| {
                            let _ = w.drop_image(old.image);
                        });
                    }
                    cx.notify();
                });
            })
            .detach();
        }
        Ok(false)
    }

    /// Draws the picture for now, and says where the clip stands.
    pub(super) fn show(
        &mut self,
        generation: u64,
        w: &Window,
        cx: &mut Context<'_, Viewer>,
    ) -> Result<Now, Failure> {
        let now = self.output.snapshot();
        let stage = match now.state {
            State::Ended => Stage::Ended,
            State::Paused => Stage::Paused,
            State::Playing | State::Preparing => Stage::Playing,
            State::Failed(AudioError::Library) => {
                return Err(Failure::Refused("The video’s sound needs PulseAudio’s client library, libpulse, on this computer. Install it, then play again.".into()))
            }
            State::Failed(why) => return Err(Failure::Refused(why.to_string().into())),
            State::Closed => return Err(Failure::Other("Playback stopped.".into())),
        };
        self.sought &= now.state == State::Preparing;
        let sample = if self.sought { self.from } else { now.sample };
        let still = self.update_picture(sample, generation, w, cx)?;
        if !still || matches!(now.state, State::Playing | State::Preparing) {
            w.request_animation_frame();
        }
        let (width, height) = self.clip.dimensions();
        // Kit has no video element. Keep only the current decoded texture.
        let picture = img(Arc::clone(&self.shown.image))
            .size_full()
            .object_fit(gpui_kit::ObjectFit::Contain);
        Ok(Now {
            stage,
            at: milliseconds(sample),
            length: self.length(),
            picture: picture.into_any_element(),
            ratio: f32::from(width) / f32::from(height),
        })
    }
}

// Even the longest admitted clip fits exactly in f32 (1,440,000 samples).
#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "30 seconds at 48 kHz"
)]
fn milliseconds(samples: usize) -> f32 {
    samples as f32 / 48.
}

#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the slider covers the clip in milliseconds"
)]
fn sample_at(ms: f32) -> usize {
    (ms * 48.).round() as usize
}

fn frame(
    clip: &Arc<Clip>,
    picture: Arc<Picture>,
    side: usize,
    executor: &gpui_kit::BackgroundExecutor,
) -> gpui_kit::Task<Shown> {
    let clip = Arc::clone(clip);
    executor.spawn(async move {
        Shown {
            image: convert(&clip, &picture.nv12, side),
            index: picture.index,
            side,
        }
    })
}

/// For each pixel shown along a `length` when the `longest` one gets at most
/// `side`, the two stored ones around its middle: the same one twice where
/// nothing is left out.
fn fit(length: usize, longest: usize, side: usize) -> Vec<(usize, usize)> {
    let shown = (length * side.min(longest)).div_ceil(longest);
    let around = |at: usize| {
        let middle = (2 * at + 1) * length - shown;
        (middle / (2 * shown), middle.div_ceil(2 * shown))
    };
    (0..shown).map(around).collect()
}

/// Has at most `side` pixels either way, as the screen has no more room: a
/// whole 1080p picture takes longer than there is at 60 a second.
///
/// Limited-range BT.601: the integer coefficients use eight fractional bits.
/// A single interleaved UV pair colors a 2×2 block of luma samples.
fn convert(clip: &Clip, nv12: &[u8], side: usize) -> Arc<RenderImage> {
    let (width, height) = clip.dimensions();
    let (width, height) = (usize::from(width), usize::from(height));
    let fit = |length| fit(length, width.max(height), side);
    let (columns, rows) = (fit(width), fit(height));
    let count = |line: &[_]| u32::try_from(line.len()).expect("no more than stored");
    let mut pixels = image::RgbaImage::new(count(&columns), count(&rows));
    let places = rows
        .iter()
        .flat_map(|row| columns.iter().map(move |column| (column, row)));
    for ((&(left, right), &(above, below)), pixel) in places.zip(pixels.pixels_mut()) {
        let (_, chroma) = clip.stored(right, below);
        let luma = |x, y| i32::from(nv12[clip.stored(x, y).0]);
        let sum = luma(left, above) + luma(right, above) + luma(left, below) + luma(right, below);
        let c = 298 * (sum - 4 * 16) / 4;
        let u = i32::from(nv12[chroma]) - 128;
        let v = i32::from(nv12[chroma + 1]) - 128;
        let channel = |offset: i32| {
            u8::try_from(((c + offset + 128) >> 8).clamp(0, 255)).expect("clamped byte")
        };
        pixel.0 = [
            channel(516 * u),
            channel(-100 * u - 208 * v),
            channel(409 * v),
            255,
        ];
    }
    Arc::new(RenderImage::new(vec![image::Frame::new(pixels)]))
}

#[cfg(test)]
mod tests {
    use super::fit;

    /// Whichever side is longer, a clip isn't converted larger than shown, and
    /// a small one keeps each of its pixels.
    #[test]
    fn a_picture_fits_the_screen_both_ways() {
        let (across, down) = (fit(1080, 1920, 768), fit(1920, 1920, 768));
        assert_eq!((across.len(), down.len()), (432, 768));
        assert_eq!((down[0], down[767]), ((0, 1), (1918, 1919)));
        assert_eq!(fit(3, 4, 768), [(0, 0), (1, 1), (2, 2)]);
    }
}
