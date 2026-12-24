//! Reads and decodes a clip whole, then presents the picture at the sound
//! output's played-through sample.

use super::{
    bar::{Now, Stage},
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
    reserve, Clip, Component, Error, Payload, Permit, Refusal, INPUT_LIMIT,
};
use std::sync::Arc;
use std::time::Duration;

/// A clip decoded whole, and its first picture.
type Loaded = (Arc<Clip>, Arc<RenderImage>);

/// Reserves the one presentation slot, before anything is read.
pub(super) fn claim() -> Result<Permit, Failure> {
    reserve().map_err(message)
}

/// Reads and decodes `file`. Dropping this cancels both.
pub(super) async fn load(
    permit: Permit,
    file: File,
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
    let first = frame(&clip, 0, executor).await;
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
        Refusal::Sound => "Only video with mono 48 kHz AAC-LC sound can be played here.",
        Refusal::SoundTiming => "This video’s sound timing can’t be played here.",
        Refusal::Layout => "This MP4’s layout can’t be played here.",
    }
    .into()
}

fn over(payload: Payload, requested: usize, limit: usize) -> String {
    const MIB: usize = 1 << 20;
    // Both in blocks of so many samples.
    let lasts = |samples: usize| {
        let seconds = (requested * samples).div_ceil(48_000);
        let limit = limit * samples / 48_000;
        format!("This video lasts {seconds} seconds. The limit is {limit}.")
    };
    match payload {
        Payload::Input => format!("Video exceeds the {} MiB file limit.", limit / MIB),
        Payload::Pictures => {
            format!("This video has {requested} pictures. The limit is {limit}.")
        }
        Payload::SoundPackets => lasts(1024),
        Payload::Length => lasts(1),
        Payload::Decoded => format!(
            "This video needs {} MiB of memory. The limit is {}.",
            requested.div_ceil(MIB),
            limit / MIB
        ),
    }
}

pub(super) struct Player {
    clip: Arc<Clip>,
    output: Playback,
    image: Arc<RenderImage>,
    sample: usize,
    pending: bool,
    seek: u64,
    samples: usize,
}

impl Player {
    pub(super) fn new(
        (clip, image): Loaded,
        _: &Window,
        _: &mut Context<'_, Viewer>,
    ) -> Result<Self, Failure> {
        let samples = clip
            .at(0)
            .expect("a supervised clip has a first picture")
            .pcm
            .len();
        #[cfg(not(test))]
        let output = Playback::play(Arc::clone(&clip));
        #[cfg(test)]
        let output = Playback::offline(Arc::clone(&clip), |_, _| {});
        let output = output.map_err(|e| Failure::Other(e.to_string().into()))?;
        Ok(Self {
            clip,
            output,
            image,
            sample: 0,
            pending: false,
            seek: 0,
            samples,
        })
    }

    /// How long the clip is, in milliseconds.
    pub(super) fn length(&self) -> f32 {
        milliseconds(self.samples)
    }

    pub(super) fn control(&mut self, command: Command) {
        match command {
            Command::Pause => self.output.pause(),
            Command::Resume => self.output.resume(),
            Command::Replay => {
                self.seek += 1;
                self.output.replay();
            }
            Command::Seek(at) => {
                self.seek += 1;
                self.output.seek(sample_at(at));
            }
        }
    }

    pub(super) fn close(self, cx: &mut App) {
        self.output.close();
        cx.drop_image(self.image, None);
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

    fn same_frame(&self, a: usize, b: usize) -> bool {
        let pixels = |s| self.clip.at(s).expect("clamped to the clip").nv12.as_ptr();
        pixels(a) == pixels(b)
    }

    fn update_picture(
        &mut self,
        sample: usize,
        generation: u64,
        w: &Window,
        cx: &mut Context<'_, Viewer>,
    ) {
        let sample = sample.min(self.samples - 1);
        if !self.pending && !self.same_frame(self.sample, sample) {
            let render = frame(&self.clip, sample, cx.background_executor());
            self.pending = true;
            let seek = self.seek;
            cx.spawn_in(w, async move |view, cx| {
                let image = render.await;
                let _ = view.update_in(cx, |view, w, cx| {
                    if !view.valid(generation, cx) {
                        return;
                    }
                    let super::State::Showing(player, _) = &mut view.state else {
                        return;
                    };
                    player.pending = false;
                    let now = player.output.snapshot();
                    let current = now.sample.min(player.samples - 1);
                    // A slow conversion still advances a playing movie. A seek
                    // retires work for the previous position, even on replay.
                    if player.seek == seek
                        && (player.same_frame(current, sample)
                            || (now.state == State::Playing && sample <= current))
                    {
                        player.sample = sample;
                        let old = std::mem::replace(&mut player.image, image);
                        w.on_next_frame(move |w, _| {
                            let _ = w.drop_image(old);
                        });
                    }
                    cx.notify();
                });
            })
            .detach();
        }
    }

    /// Draws the picture for now, and says where the clip stands.
    pub(super) fn show(
        &mut self,
        generation: u64,
        w: &Window,
        cx: &mut Context<'_, Viewer>,
    ) -> Result<Now, Failure> {
        let now = self.output.snapshot();
        if matches!(now.state, State::Playing | State::Preparing) {
            w.request_animation_frame();
        }
        if now.state != State::Preparing {
            self.update_picture(now.sample, generation, w, cx);
        }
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
        let (width, height) = self.clip.dimensions();
        // Kit has no video element. Keep only the current decoded texture.
        let picture = img(Arc::clone(&self.image))
            .size_full()
            .object_fit(gpui_kit::ObjectFit::Contain);
        Ok(Now {
            stage,
            at: milliseconds(now.sample),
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

pub(super) fn frame(
    clip: &Arc<Clip>,
    sample: usize,
    executor: &gpui_kit::BackgroundExecutor,
) -> gpui_kit::Task<Arc<RenderImage>> {
    let clip = Arc::clone(clip);
    executor.spawn(async move { picture(&clip, sample) })
}

/// Limited-range BT.601: the integer coefficients use eight fractional bits.
/// A single interleaved UV pair colors a 2×2 block of luma samples.
fn picture(clip: &Clip, sample: usize) -> Arc<RenderImage> {
    let (width, height) = clip.dimensions();
    let (y, uv) = clip
        .at(sample)
        .expect("a sample inside the clip")
        .nv12
        .split_at(usize::from(width) * usize::from(height));
    let stride = usize::from(width);
    let mut pixels = image::RgbaImage::new(width.into(), height.into());
    for (i, pixel) in pixels.pixels_mut().enumerate() {
        let c = 298 * (i32::from(y[i]) - 16);
        let pair = i / stride / 2 * stride + ((i % stride) & !1);
        let u = i32::from(uv[pair]) - 128;
        let v = i32::from(uv[pair + 1]) - 128;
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
