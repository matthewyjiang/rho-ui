//! The bot's face, one of six drawings of open-bot-avatar (MIT, commit
//! `e10afe4`, <https://github.com/DominikScholz/open-bot-avatar>; its notice is
//! beside them in `assets/faces`), in its own colour on light and dark.

use crate::live::BotActivity;
use bot_mascot_core::{
    Animator, AnimatorInput, AvatarState, PreparedAvatar, RenderOptions, StateInput,
};
use gpui_kit::{img, App, IntoElement, Rems, RenderImage, Styled as _, Window};
use rho_ui_core::BotFace;
use std::{sync::Arc, time::Duration};

/// The activity mascot above the composer.
pub(crate) const BESIDE: Rems = Rems(1.75);

/// Each face a bot can be given, and its name.
pub(crate) const FACES: [(BotFace, &str); 6] = [
    (BotFace::Chat, "Chat"),
    (BotFace::Cat, "Cat"),
    (BotFace::Bunny, "Bunny"),
    (BotFace::Cloud, "Cloud"),
    (BotFace::Shield, "Shield"),
    (BotFace::Sprout, "Sprout"),
];

const fn path(face: BotFace) -> &'static str {
    match face {
        BotFace::Cat => "faces/cat.svg",
        BotFace::Bunny => "faces/bunny.svg",
        BotFace::Cloud => "faces/cloud.svg",
        BotFace::Shield => "faces/shield.svg",
        BotFace::Sprout => "faces/sprout.svg",
        // And for one a newer rho sends.
        _ => "faces/chat.svg",
    }
}

pub(crate) fn asset(path: &str) -> Option<&'static [u8]> {
    Some(match path {
        "faces/chat.svg" => include_bytes!("../../../assets/faces/chat.svg"),
        "faces/cat.svg" => include_bytes!("../../../assets/faces/cat.svg"),
        "faces/bunny.svg" => include_bytes!("../../../assets/faces/bunny.svg"),
        "faces/cloud.svg" => include_bytes!("../../../assets/faces/cloud.svg"),
        "faces/shield.svg" => include_bytes!("../../../assets/faces/shield.svg"),
        "faces/sprout.svg" => include_bytes!("../../../assets/faces/sprout.svg"),
        _ => return None,
    })
}

pub(crate) fn face(face: BotFace, size: Rems) -> impl IntoElement {
    img(path(face)).size(size).flex_shrink_0()
}

pub(crate) const TICK: Duration = Duration::from_nanos(1_000_000_000 / 30);

/// The SVGs include the extrusion and a fixed pose. Their companion files
/// contain just the original outlines and eye positions, before projection.
fn drawing(face: BotFace) -> (PreparedAvatar, &'static str) {
    let (source, color) = match face {
        BotFace::Cat => (include_str!("../../../assets/faces/cat.json"), "#f8a01c"),
        BotFace::Bunny => (include_str!("../../../assets/faces/bunny.json"), "#ec4899"),
        BotFace::Cloud => (include_str!("../../../assets/faces/cloud.json"), "#14b3a5"),
        BotFace::Shield => (include_str!("../../../assets/faces/shield.json"), "#1f7cf2"),
        BotFace::Sprout => (include_str!("../../../assets/faces/sprout.json"), "#1fbf68"),
        _ => (include_str!("../../../assets/faces/chat.json"), "#8b5cf6"),
    };
    let def = serde_json::from_str(source).expect("bundled avatar definition");
    (
        PreparedAvatar::new(&def, None).expect("valid bundled face"),
        color,
    )
}

#[derive(PartialEq, Eq)]
struct Pose {
    bot: BotActivity,
    tick: Option<u128>,
    side: u32,
}

pub(crate) struct Picture {
    pose: Pose,
    drawing: (PreparedAvatar, &'static str),
    image: Arc<RenderImage>,
}

impl Picture {
    // Kit has no animated avatar. Keep only the raster currently on screen,
    // including through the fade. A transcript refresh needn't advance the pose.
    pub(crate) fn sample(
        last: Option<Self>,
        animator: &mut Animator,
        elapsed: Duration,
        bot: BotActivity,
        window: &mut Window,
        cx: &App,
    ) -> Self {
        let side = u32::from(
            BESIDE
                .to_pixels(window.rem_size())
                .scale(window.scale_factor()),
        )
        .max(1);
        let tick = (!cx.reduce_motion()).then(|| elapsed.as_nanos() / TICK.as_nanos());
        let pose = Pose { bot, tick, side };
        let drawing = if let Some(old) = last {
            if old.pose == pose {
                return old;
            }
            let _ = window.drop_image(old.image);
            if old.pose.bot.face == bot.face {
                old.drawing
            } else {
                drawing(bot.face)
            }
        } else {
            drawing(bot.face)
        };
        let image = pose.paint(animator, elapsed, &drawing);
        Self {
            pose,
            drawing,
            image,
        }
    }

    pub(crate) fn element(&self) -> impl IntoElement {
        img(Arc::clone(&self.image)).size(BESIDE).flex_shrink_0()
    }

    pub(crate) fn release(self, cx: &mut App) {
        cx.drop_image(self.image, None);
    }
}

impl Pose {
    fn paint(
        &self,
        animator: &mut Animator,
        elapsed: Duration,
        (avatar, color): &(PreparedAvatar, &'static str),
    ) -> Arc<RenderImage> {
        let Self { bot, tick, side } = *self;
        let time = elapsed.as_secs_f64();
        let still = tick.is_none();
        let state = Some(StateInput::BuiltIn(if bot.typing {
            AvatarState::Idle
        } else {
            AvatarState::Working
        }));
        let step = animator.step(&AnimatorInput {
            now: 1000. * time,
            state: state.clone(),
            mood: None,
            motion: None,
            target: bot.typing.then_some([1., 0.1]),
            hold: false,
            reduced_motion: still,
        });
        let frame = avatar.frame(&RenderOptions {
            time: Some(time),
            state,
            state_age: Some(step.state_age),
            gaze: step.gaze,
            reduced_motion: still,
            motion_blend: step.motion_blend,
            color: Some((*color).into()),
            eye_color: Some(
                if bot.face == BotFace::Cat {
                    "#1c1d21"
                } else {
                    "#ffffff"
                }
                .into(),
            ),
            ..RenderOptions::default()
        });
        let pixmap = bot_mascot_render::paint_flat_frame(&frame, side, side, 0., 0., 100.);
        // tiny-skia paints premultiplied RGBA; GPUI takes straight BGRA.
        let mut pixels = image::RgbaImage::new(side, side);
        for (dest, src) in pixels.pixels_mut().zip(pixmap.pixels()) {
            let c = src.demultiply();
            *dest = image::Rgba([c.blue(), c.green(), c.red(), c.alpha()]);
        }
        Arc::new(RenderImage::new([image::Frame::new(pixels)]))
    }
}

/// An SVG can display in the picker but have eye dimensions outside the
/// animator's range, as Chat did. Check the first working frame of each.
#[test]
fn every_bot_face_can_work() {
    for (face, name) in FACES {
        let pose = Pose {
            bot: BotActivity {
                face,
                typing: false,
            },
            tick: Some(0),
            side: 28,
        };
        let image = pose.paint(&mut Animator::new(), Duration::ZERO, &drawing(face));
        let pixels = image.as_bytes(0).expect("first frame");
        assert!(
            pixels.as_chunks::<4>().0.iter().any(|p| p[3] == 255),
            "{name}"
        );
    }
}
