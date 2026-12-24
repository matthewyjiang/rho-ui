//! Present the picture at the sound output's played-through sample.

use super::{button, Failure, Viewer};
use crate::design::space;
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::Button,
    h_flex,
    slider::{Slider, SliderEvent, SliderState},
    v_flex, ActiveTheme as _,
};
use gpui_kit::{
    img, AnyElement, App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, RenderImage, SharedString, Styled as _, StyledImage as _, Subscription,
    Window,
};
use rho_ui_media::{
    audio::{AudioError, Playback, State},
    Clip,
};
use std::sync::Arc;
use std::time::Duration;

const RATE: usize = 48_000;

pub(super) struct Player {
    clip: Arc<Clip>,
    output: Playback,
    image: Arc<RenderImage>,
    sample: usize,
    pending: bool,
    seek: u64,
    progress: f32,
    length: usize,
    slider: Entity<SliderState>,
    _events: Subscription,
}

impl Player {
    pub(super) fn new(
        clip: Arc<Clip>,
        image: Arc<RenderImage>,
        w: &Window,
        cx: &mut Context<'_, Viewer>,
    ) -> Result<Self, SharedString> {
        let length = clip
            .at(0)
            .expect("a supervised clip has a first picture")
            .pcm
            .len();
        let slider = cx.new(|_| {
            SliderState::new()
                .min(0.)
                .max(milliseconds(length))
                .step(1.)
        });
        let events = cx.subscribe_in(&slider, w, |view, _, event, _, cx| {
            if !view.valid(view.generation, cx) {
                return;
            }
            let super::State::Showing(player) = &mut view.state else {
                return;
            };
            if let SliderEvent::Release(value) = event {
                player.progress = value.start();
                player.seek += 1;
                player.output.seek(sample_at(value.start()));
                cx.notify();
            }
        });
        #[cfg(not(test))]
        let output = Playback::play(Arc::clone(&clip));
        #[cfg(test)]
        let output = Playback::offline(Arc::clone(&clip), |_, _| {});
        let output = output.map_err(|e| SharedString::from(e.to_string()))?;
        Ok(Self {
            clip,
            output,
            image,
            sample: 0,
            pending: false,
            seek: 0,
            progress: 0.,
            length,
            slider,
            _events: events,
        })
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
        let sample = sample.min(self.length - 1);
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
                    let super::State::Showing(player) = &mut view.state else {
                        return;
                    };
                    player.pending = false;
                    let now = player.output.snapshot();
                    let current = now.sample.min(player.length - 1);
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

    pub(super) fn draw(
        &mut self,
        close: Button,
        generation: u64,
        w: &mut Window,
        cx: &mut Context<'_, Viewer>,
    ) -> Result<AnyElement, Failure> {
        let now = self.output.snapshot();
        if matches!(now.state, State::Playing | State::Preparing) {
            w.request_animation_frame();
        }
        if now.state != State::Preparing {
            self.update_picture(now.sample, generation, w, cx);
        }
        // Kit can draw between moving the thumb and delivering its Change
        // event. Don't overwrite a user's uncommitted seek on that frame.
        let thumb = self.slider.read(cx).value().start();
        let progress = milliseconds(now.sample);
        if thumb.to_bits() == self.progress.to_bits()
            && progress.to_bits() != self.progress.to_bits()
        {
            self.progress = progress;
            self.slider.update(cx, |slider, cx| {
                slider.set_value(progress, w, cx);
            });
        }
        let (id, label, icon, action): (_, _, _, fn(&Playback)) = match now.state {
            State::Ended => ("video-replay", "Replay", Lucide::RotateCw, Playback::replay),
            State::Paused => ("video-resume", "Resume", Lucide::Play, Playback::resume),
            State::Playing | State::Preparing => {
                ("video-pause", "Pause", Lucide::Pause, Playback::pause)
            }
            State::Failed(AudioError::Library) => {
                return Err(Failure::Refused("The video’s sound needs PulseAudio’s client library, libpulse, on this computer. Install it, then play again.".into()))
            }
            State::Failed(why) => return Err(Failure::Refused(why.to_string().into())),
            State::Closed => return Err(Failure::Other("Playback stopped.".into())),
        };
        let toggle = button(id, label, icon).on_click(cx.listener(move |view, _, _, cx| {
            if !view.valid(generation, cx) {
                return;
            }
            if let super::State::Showing(p) = &mut view.state {
                if now.state == State::Ended {
                    p.seek += 1;
                }
                action(&p.output);
                cx.notify();
            }
        }));
        let (width, height) = self.clip.dimensions();
        let track = gpui_kit::div()
            .id("video-track")
            .test_support()
            .flex_1()
            .min_w_0()
            .child(Slider::new(&self.slider).accessibility_label("Seek"));
        let time = gpui_kit::div()
            .text_xs()
            .text_color(cx.theme().muted_foreground)
            .child(format!(
                "{} / {}",
                timestamp(now.sample),
                timestamp(self.length)
            ));
        // Kit has no video element. Keep only the current decoded texture.
        Ok(v_flex()
            .w_full()
            .gap(space::PART)
            .child(
                gpui_kit::div()
                    .id("video-frame")
                    .test_support()
                    .w_full()
                    .aspect_ratio(f32::from(width) / f32::from(height))
                    .max_h(gpui_kit::rems(24.))
                    .child(
                        img(Arc::clone(&self.image))
                            .size_full()
                            .object_fit(gpui_kit::ObjectFit::Contain),
                    ),
            )
            .child(
                h_flex()
                    .id("video-bar")
                    .test_support()
                    .w_full()
                    .gap(space::SIBLING)
                    .child(toggle)
                    .child(track)
                    .child(time)
                    .child(close),
            )
            .into_any_element())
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

fn timestamp(samples: usize) -> String {
    format!("0:{:02}", samples / RATE)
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
