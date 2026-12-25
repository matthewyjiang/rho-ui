//! What a video shows while it is open, whichever [`super::player`] plays
//! it: its picture, and under that a bar to pause, seek and close it.

use super::{button, Command, Viewer};
use crate::{design::space, scroll_keys::SLIDER_CONTEXT};
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::Button,
    h_flex,
    slider::{Slider, SliderEvent, SliderState},
    v_flex, ActiveTheme as _,
};
use gpui_kit::{
    AnyElement, AppContext as _, Context, Entity, FocusHandle, InteractiveElement as _,
    IntoElement, ParentElement as _, Rems, Styled as _, Subscription, Window,
};
use std::time::Duration;

/// The most room a picture has, either way.
pub(super) const SIDE: Rems = gpui_kit::rems(24.);

/// That, in the screen's own pixels.
pub(super) fn side(w: &Window) -> usize {
    let pixels = SIDE.to_pixels(w.rem_size()) * w.scale_factor();
    usize::try_from(pixels.ceil().to_i32()).unwrap_or(1).max(1)
}

/// Where a clip stands. Its times are in milliseconds, as the slider's.
pub(super) struct Now {
    pub(super) stage: Stage,
    pub(super) at: f32,
    pub(super) length: f32,
    pub(super) picture: AnyElement,
    /// The picture's width over its height.
    pub(super) ratio: f32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Stage {
    Playing,
    Paused,
    Ended,
}

/// How many steps the slider has. Kit's has one step for all: a drag lands on
/// the nearest, an arrow key moves by one, and Page Up and Page Down by ten. So
/// many that a drag lands within 2 of its 253 pixels, and an arrow still shows.
const STEPS: f32 = 200.;

/// The slider, and where the clip last moved it.
pub(super) struct Track {
    slider: Entity<SliderState>,
    progress: f32,
    _events: Subscription,
}

impl Track {
    /// The track of a clip that lasts `length` milliseconds.
    pub(super) fn new(length: f32, w: &Window, cx: &mut Context<'_, Viewer>) -> Self {
        let step = (length / STEPS).max(1.);
        let slider = cx.new(|_| SliderState::new().min(0.).max(length).step(step));
        let events = cx.subscribe_in(&slider, w, |view, _, event, _, cx| {
            if let SliderEvent::Release(value) = event {
                view.control(view.generation, Command::Seek(value.start()), cx);
            }
        });
        Self {
            slider,
            progress: 0.,
            _events: events,
        }
    }

    /// The user moved the slider to `at`.
    pub(super) fn sought(&mut self, at: f32) {
        self.progress = at;
    }

    fn follow(&mut self, at: f32, w: &mut Window, cx: &mut Context<'_, Viewer>) {
        // Kit can draw between moving the thumb and delivering its Change
        // event. Don't overwrite a user's uncommitted seek on that frame.
        let thumb = self.slider.read(cx).value().start();
        if thumb.to_bits() == self.progress.to_bits() && at.to_bits() != self.progress.to_bits() {
            self.progress = at;
            self.slider.update(cx, |slider, cx| {
                slider.set_value(at, w, cx);
            });
        }
    }
}

pub(super) fn draw(
    now: Now,
    track: &mut Track,
    close: Button,
    focus: &FocusHandle,
    generation: u64,
    w: &mut Window,
    cx: &mut Context<'_, Viewer>,
) -> AnyElement {
    track.follow(now.at, w, cx);
    let (id, label, icon, command) = match now.stage {
        Stage::Ended => ("video-replay", "Replay", Lucide::RotateCw, Command::Replay),
        Stage::Paused => ("video-resume", "Resume", Lucide::Play, Command::Resume),
        Stage::Playing => ("video-pause", "Pause", Lucide::Pause, Command::Pause),
    };
    let toggle = button(id, label, icon)
        .track_focus(focus)
        .on_click(cx.listener(move |view, _, _, cx| {
            view.control(generation, command, cx);
        }));
    let track = gpui_kit::div()
        .id("video-track")
        .key_context(SLIDER_CONTEXT)
        .test_support()
        .flex_1()
        .min_w_0()
        .child(Slider::new(&track.slider).accessibility_label("Seek"));
    let time = gpui_kit::div()
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .child(format!("{} / {}", timestamp(now.at), timestamp(now.length)));
    v_flex()
        .w_full()
        .gap(space::PART)
        .child(
            gpui_kit::div()
                .id("video-frame")
                .test_support()
                .w_full()
                .aspect_ratio(now.ratio)
                .max_h(SIDE)
                .child(now.picture),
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
        .into_any_element()
}

fn timestamp(milliseconds: f32) -> String {
    let at = Duration::try_from_secs_f32(milliseconds / 1000.).unwrap_or_default();
    format!("{}:{:02}", at.as_secs() / 60, at.as_secs() % 60)
}
