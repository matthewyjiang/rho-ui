//! The bot's face, one of six drawings of open-bot-avatar (MIT, commit
//! `e10afe4`, <https://github.com/DominikScholz/open-bot-avatar>; its notice is
//! beside them in `assets/faces`), in its own colour on light and dark.

use gpui_kit::{img, IntoElement, Rems, Styled as _};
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
