//! The bot's face, one of six drawings of open-bot-avatar (MIT, commit
//! `e10afe4`, <https://github.com/DominikScholz/open-bot-avatar>; its notice is
//! beside them in `assets/faces`), in its own colour on light and dark.

use gpui_kit::{div, img, rgb, IntoElement, ParentElement as _, Rems, Styled as _};
use rho_ui_core::BotFace;

/// Beside a message, as wide as the column it stands in there.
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

/// In the six bundled SVGs the only rectangles are the two eyes. Kit
/// caches this separate image once, not a new SVG for every frame.
pub(crate) fn body(path: &str) -> Option<Vec<u8>> {
    let svg = str::from_utf8(asset(path.strip_prefix("active/")?)?).ok()?;
    Some(
        svg.replace("<rect ", "<rect visibility=\"hidden\" ")
            .into_bytes(),
    )
}

/// Eyes in the drawing's 100 × 100 coordinate space. Kit has no animated
/// avatar, so keep the body still and place the two rounded strokes over it.
pub(crate) fn active(face: BotFace, look: Look) -> impl IntoElement {
    let (x, y) = match face {
        BotFace::Cat => (41., 37.),
        BotFace::Bunny => (41., 57.),
        BotFace::Cloud => (46., 51.),
        BotFace::Sprout => (43., 66.),
        _ => (46., 39.),
    };
    let ink = if face == BotFace::Cat {
        rgb(0x1c_1d_21)
    } else {
        rgb(0xff_ff_ff)
    };
    let unit = BESIDE * 0.01;
    let eye = |offset: f32| {
        div()
            .absolute()
            .rounded_full()
            .bg(ink)
            .left(unit * (x + look.dx + offset - look.width / 2.))
            .top(unit * (y + look.dy - look.height / 2.))
            .w(unit * look.width)
            .h(unit * look.height)
    };
    div()
        .relative()
        .size(BESIDE)
        .flex_shrink_0()
        .child(img(format!("active/{}", path(face))).size(BESIDE))
        .child(eye(-9.))
        .child(eye(9.))
}

#[derive(Clone, Copy)]
pub(crate) struct Look {
    dx: f32,
    dy: f32,
    width: f32,
    height: f32,
}

impl Look {
    /// One glance and blink over three bobs. Hold the low, intent gaze
    /// longer than the glance up so the eyes don't dart on every beat.
    pub(crate) fn working(phase: f32) -> Self {
        let ramp = |start: f32, end: f32| ((phase - start) / (end - start)).clamp(0., 1.);
        let glance = ramp(0.14, 0.18) - ramp(0.43, 0.47);
        let blink = ramp(0.45, 0.47) - ramp(0.49, 0.51);
        Self {
            dx: 10. * glance,
            dy: 4. - 7. * glance,
            width: 9. + 4. * blink,
            height: (12. + 8. * glance) * (1. - blink) + 4. * blink,
        }
    }

    /// Bright, wide eyes facing the dots.
    pub(crate) const TYPING: Self = Self {
        dx: 12.,
        dy: 1.,
        width: 10.,
        height: 21.,
    };
}
