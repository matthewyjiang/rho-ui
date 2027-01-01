//! How much room the editor's page has, and what gives way when it is short.

use nsh_core::prelude::*;

use super::tiles::{OVER_EYES, RING, UNDER_EYES};
use crate::controls;

/// Between the header and the bot, and the bot and the name.
pub(super) const OVER_BOT: Points = px(8.);
pub(super) const UNDER_BOT: Points = px(12.);
/// Between name, tabs, their content and the Discord row.
pub(super) const GAP: Points = px(12.);
/// Over the button at the bottom.
pub(super) const OVER_SAVE: Points = px(8.);

const BOT: Points = px(168.);
const SMALL_BOT: Points = px(88.);
/// The least of a tab's content that is worth a scroll view of its own.
const LEAST_CONTENT: Points = px(160.);
/// A bot smaller than the dice beside it says nothing.
const LEAST_BOT: Points = px(62.);

/// The sizes of a tab's tiles.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Tiles {
    /// A shape's tile and its bot.
    pub(super) shape: (Points, Points),
    /// A material's least height and its bot.
    pub(super) material: (Points, Points),
    /// From a material's tile to its bot.
    pub(super) over_bot: Points,
    /// Over the first color's ring: it starts as far under the tabs as the
    /// bots in the tiles.
    pub(super) over_ring: Points,
    /// Over the word `Depth`.
    pub(super) over_depth: Points,
    /// What each tab takes.
    pub(super) shapes: Points,
    pub(super) colors: Points,
    pub(super) materials: Points,
}

impl Tiles {
    fn new(small: bool, scale: f32) -> Self {
        let (shape, material, over_depth) = if small {
            ((px(56.), px(48.)), (px(84.), px(48.)), px(4.))
        } else {
            ((px(72.), px(56.)), (px(100.), px(64.)), px(16.))
        };
        let (over_bot, over_ring) = if small {
            (px(4.), px(8.))
        } else {
            (px(7.), px(12.))
        };
        // 3 under the bot, and 7 under its name.
        let material = (
            material
                .0
                .max(over_bot + material.1 + px(10.) + px(18.) * scale),
            material.1,
        );
        let depth = over_depth + px(20.) * scale + px(44.);
        Self {
            shape,
            material,
            over_bot,
            over_ring,
            over_depth,
            shapes: shape.0 * 4. + px(18.),
            // Three rows of circles with their rings, and the word `Eyes`.
            colors: over_ring
                + OVER_EYES
                + UNDER_EYES
                + RING * 4.
                + px(44. * 3. + 20.)
                + px(20.) * scale,
            materials: material.0 * 2. + px(6.) + depth,
        }
    }

    /// What the tallest tab takes.
    fn content(self) -> Points {
        self.shapes.max(self.colors).max(self.materials)
    }
}

/// The sizes of a page.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Plan {
    pub(super) bot: Points,
    pub(super) tiles: Tiles,
    /// Whether everything between header and Discord row scrolls together,
    /// rather than the content under the tabs alone.
    pub(super) scrolls: bool,
}

/// What stays over the keyboard while he types the name.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Typing {
    /// The bot's size, 0 to leave it out.
    pub(super) bot: Points,
    pub(super) save: bool,
    pub(super) header: bool,
}

/// What a page shows besides the bot and a tab's content, each part's height.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Parts {
    pub(super) header: Points,
    pub(super) name: Points,
    pub(super) tabs: Points,
    pub(super) discord: Option<Points>,
    pub(super) save: Points,
}

impl Plan {
    /// The sizes in `height` between the safe areas, at text size `scale`.
    pub(super) fn new(height: Points, parts: Parts, scale: f32) -> Self {
        let fixed = parts.header
            + OVER_BOT
            + UNDER_BOT
            + parts.name
            + GAP
            + parts.tabs
            + GAP
            + parts.discord.map_or(px(0.), |row| GAP + row)
            + OVER_SAVE
            + parts.save;
        let room = height - fixed;
        let tiles = Tiles::new(false, scale);
        let bot = (room - tiles.content()).min(BOT);
        if bot >= SMALL_BOT {
            return Self {
                bot,
                tiles,
                scrolls: false,
            };
        }
        let tiles = Tiles::new(true, scale);
        Self {
            bot: SMALL_BOT,
            tiles,
            scrolls: room - SMALL_BOT < LEAST_CONTENT,
        }
    }

    /// The sizes where Rho saves no looks: `content` stands under the name,
    /// without tabs.
    pub(super) fn plain(height: Points, parts: Parts, content: Points) -> Self {
        let around = parts.header + OVER_BOT + UNDER_BOT + parts.name + OVER_SAVE + parts.save;
        let bot = (height - around - content).min(BOT);
        Self {
            bot: bot.max(SMALL_BOT),
            tiles: Tiles::new(false, 1.),
            scrolls: bot < SMALL_BOT,
        }
    }

    /// What the page shows while the keyboard leaves `height` under the safe
    /// area. The name always has its room.
    pub(super) fn typing(self, height: Points, parts: Parts) -> Typing {
        let save = parts.header + parts.name + OVER_SAVE + parts.save + GAP;
        let bot = (height - save - OVER_BOT - UNDER_BOT).min(self.bot);
        Typing {
            bot: if bot < LEAST_BOT { px(0.) } else { bot },
            save: height >= save,
            header: height >= parts.header + parts.name + GAP,
        }
    }
}

pub(super) fn header_height() -> Points {
    crate::composer::header_height()
}

pub(super) fn button_height() -> Points {
    px(48.).max(px(22.) * font_scale() + px(26.))
}

/// The width between the side margins.
pub(super) fn width() -> Points {
    window().width - safe_area().left - safe_area().right - controls::MARGIN * 2.
}

#[cfg(test)]
mod tests {
    use super::*;

    const PARTS: Parts = Parts {
        header: px(48.),
        name: px(48.),
        tabs: px(52.),
        discord: Some(px(44.)),
        save: px(48.),
    };

    /// The heights are the build sheet's, between the safe areas.
    #[test]
    fn the_bot_gives_way_first_then_the_tiles_then_the_page_scrolls() {
        let at = |height| Plan::new(px(height), PARTS, 1.);
        let drawn = at(778.);
        assert_eq!((drawn.bot, drawn.tiles.content()), (BOT, px(306.)));
        // 390 x 844.
        assert_eq!(at(763.).bot, px(153.));
        // 375 x 667: it just fits.
        let small = at(635.);
        assert_eq!((small.bot, small.tiles.content()), (px(88.), px(242.)));
        assert!(!small.scrolls);
        // Sideways.
        assert!(at(369.).scrolls);
    }

    #[test]
    fn the_keyboard_leaves_the_name_when_little_else_fits() {
        let plan = Plan::new(px(778.), PARTS, 1.);
        let at = |height| {
            let typing = plan.typing(px(height), PARTS);
            (typing.bot, typing.save, typing.header)
        };
        assert_eq!(at(476.), (BOT, true, true));
        assert_eq!(at(300.), (px(116.), true, true));
        // Sideways, then with larger and larger text.
        assert_eq!(at(186.), (px(0.), true, true));
        assert_eq!(at(163.), (px(0.), false, true));
        assert_eq!(at(107.), (px(0.), false, false));
    }
}
