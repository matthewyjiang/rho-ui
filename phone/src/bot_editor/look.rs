//! What a person makes of a bot's look.

use std::hash::{BuildHasher as _, Hasher as _};

use rho_mobile_core::{BotLook, ListedBot};
use rho_ui_mascot::{BODIES, EYES, Look, Material, Rgb, Shape, automatic_eyes};

use crate::portrait;

/// What a color is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Part {
    Body,
    Eyes,
}

impl Part {
    /// The ready colors.
    pub(super) fn ready(self) -> &'static [(&'static str, Rgb)] {
        match self {
            Self::Body => &BODIES,
            Self::Eyes => &EYES,
        }
    }
}

/// A look being edited.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Draft {
    look: Look,
    /// Whether the person picked the eyes, here or before. They follow the
    /// body and the material until then.
    picked_eyes: bool,
    /// Whether the shape or the material shown stands in for one of a newer
    /// app.
    stands_in: (bool, bool),
}

impl Draft {
    /// The look an editor opens with: a new bot's without `bot`.
    pub(super) fn new(bot: Option<&ListedBot>) -> Self {
        let saved = bot.and_then(|bot| bot.look.as_ref());
        let look = bot.map_or_else(Look::default, |bot| {
            let face = portrait::original(bot.face);
            bot.look.as_ref().map_or(face, |saved| known(saved, face))
        });
        Self {
            look,
            picked_eyes: saved.is_some(),
            stands_in: saved.map_or_default(|saved| {
                (
                    saved.shape != look.shape.id(),
                    saved.material != look.material.id(),
                )
            }),
        }
    }

    pub(super) fn look(self) -> Look {
        self.look
    }

    pub(super) fn picked_eyes(self) -> bool {
        self.picked_eyes
    }

    /// The color of `part`.
    pub(super) fn color(self, part: Part) -> Rgb {
        match part {
            Part::Body => self.look.body,
            Part::Eyes => self.look.eyes,
        }
    }

    /// Whether the color of `part` isn't a ready one.
    pub(super) fn other(self, part: Part) -> bool {
        let now = self.color(part);
        part.ready().iter().all(|&(_, ready)| ready != now)
    }

    /// Whether `self` is to be saved, if the editor opened with `first`.
    pub(super) fn changed(self, first: Self) -> bool {
        self.look != first.look || self.stands_in != first.stands_in
    }

    /// The shape and material shown as picked.
    pub(super) fn picked(self, first: Self) -> (Option<Shape>, Option<Material>) {
        let (shape, material) = if self.changed(first) {
            (false, false)
        } else {
            self.stands_in
        };
        (
            (!shape).then_some(self.look.shape),
            (!material).then_some(self.look.material),
        )
    }

    pub(super) fn with_shape(mut self, shape: Shape) -> Self {
        self.look.shape = shape;
        self.stands_in.0 = false;
        self
    }

    /// It in `material`, as its tile shows it.
    pub(super) fn with_material(mut self, material: Material) -> Self {
        self.look.material = material;
        self.stands_in.1 = false;
        self.follow()
    }

    pub(super) fn with_color(mut self, part: Part, color: Rgb) -> Self {
        match part {
            Part::Body => self.look.body = color,
            Part::Eyes => {
                self.look.eyes = color;
                self.picked_eyes = true;
            }
        }
        self.follow()
    }

    pub(super) fn with_depth(mut self, depth: u8) -> Self {
        self.look.depth = depth.clamp(3, 8);
        self
    }

    /// Another shape, material and body. The depth stays.
    pub(super) fn surprise(mut self) -> Self {
        fn any<T: Copy>(of: &[T]) -> T {
            let random = std::hash::RandomState::new().build_hasher().finish();
            of[(random % of.len() as u64) as usize]
        }
        self.look.shape = any(Shape::ALL);
        self.look.material = any(Material::ALL);
        self.look.body = any(&BODIES).1;
        self.picked_eyes = false;
        self.stands_in = (false, false);
        self.follow()
    }

    fn follow(mut self) -> Self {
        if !self.picked_eyes {
            self.look.eyes = automatic_eyes(self.look.body, self.look.material);
        }
        self
    }
}

/// What this app knows of `saved`, each other part as in `face`. A portrait
/// leaves the whole look out instead, but here that would be saved over it.
fn known(saved: &BotLook, face: Look) -> Look {
    Look {
        shape: Shape::from_id(&saved.shape).unwrap_or(face.shape),
        material: Material::from_id(&saved.material).unwrap_or(face.material),
        body: parse_hex(&saved.body).unwrap_or(face.body),
        eyes: parse_hex(&saved.eyes).unwrap_or(face.eyes),
        depth: if (3..=8).contains(&saved.depth) {
            saved.depth
        } else {
            face.depth
        },
    }
}

/// `look` as Rho keeps it.
pub(super) fn saved(look: Look) -> BotLook {
    BotLook {
        shape: look.shape.id().into(),
        material: look.material.id().into(),
        body: hex(look.body).to_lowercase(),
        eyes: hex(look.eyes).to_lowercase(),
        depth: look.depth,
    }
}

/// `#7A9E2B`.
pub(super) fn hex([r, g, b]: Rgb) -> String {
    format!("#{r:02X}{g:02X}{b:02X}")
}

/// The color a person typed, without its transparency.
pub(super) fn parse_hex(typed: &str) -> Option<Rgb> {
    let digits = typed.trim().trim_start_matches('#');
    let digits: Vec<u8> = digits
        .chars()
        .map(|c| c.to_digit(16).map(|digit| digit as u8))
        .collect::<Option<_>>()?;
    match *digits.as_slice() {
        [r, g, b] | [r, g, b, _] => Some([r * 17, g * 17, b * 17]),
        [a, b, c, d, e, f] | [a, b, c, d, e, f, _, _] => Some([a * 16 + b, c * 16 + d, e * 16 + f]),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rho_mobile_core::BotFace;

    fn bot(look: Option<(&str, &str)>) -> ListedBot {
        ListedBot {
            id: "cove".into(),
            name: "Cove".into(),
            face: BotFace::Sprout,
            look: look.map(|(shape, material)| BotLook {
                shape: shape.into(),
                material: material.into(),
                body: "#1f7cf2".into(),
                eyes: "#ffffff".into(),
                depth: 4,
            }),
            picture_waits: None,
        }
    }

    #[test]
    fn a_stand_in_isnt_picked_or_saved_until_the_look_changes() {
        let first = Draft::new(Some(&bot(Some(("hologram", "linen")))));
        assert_eq!(first.picked(first), (None, None));
        assert!(!first.changed(first));
        // Tapping what stands in keeps it, though the picture is the same.
        let kept = first.with_shape(Shape::Sprout);
        assert_eq!(kept.look(), first.look());
        assert!(kept.changed(first));
        assert_eq!(kept.picked(first).0, Some(Shape::Sprout));

        let known = Draft::new(Some(&bot(Some(("ghost", "linen")))));
        assert_eq!(known.picked(known), (Some(Shape::Ghost), None));
    }

    #[test]
    fn another_shape_for_one_of_a_newer_app_keeps_the_rest_of_the_look() {
        let first = Draft::new(Some(&bot(Some(("hologram", "glass")))));
        let look = first.with_shape(Shape::Ghost).look();
        assert_eq!((look.shape, look.material), (Shape::Ghost, Material::Glass));
        assert_eq!((look.body, look.eyes), ([0x1f, 0x7c, 0xf2], [0xff; 3]));
        assert_eq!(look.depth, 4);
    }

    #[test]
    fn eyes_follow_the_body_and_material_until_picked() {
        const DARK: Rgb = EYES[1].1;
        const WHITE: Rgb = EYES[0].1;
        let blue = BODIES[4].1;
        let draft = Draft::new(None).with_color(Part::Body, blue);
        assert_eq!(draft.look().eyes, WHITE);
        assert_eq!(draft.with_material(Material::Metal).look().eyes, DARK);
        let picked = draft.with_color(Part::Eyes, WHITE);
        assert_eq!(picked.with_material(Material::Metal).look().eyes, WHITE);
        let any = picked.surprise();
        assert!(!any.picked_eyes());
        assert_eq!(any.look().depth, 6);
        // A saved look's eyes were picked.
        let saved = Draft::new(Some(&bot(Some(("ghost", "flat")))));
        assert_eq!(saved.with_material(Material::Metal).look().eyes, WHITE);
    }

    #[test]
    fn a_typed_color_loses_its_transparency() {
        for typed in ["#7A9E2B", "7a9e2b", " #7a9e2b80 "] {
            assert_eq!(parse_hex(typed), Some([0x7a, 0x9e, 0x2b]), "{typed}");
        }
        assert_eq!(parse_hex("#fa08"), Some([0xff, 0xaa, 0]));
        for typed in ["", "#12345", "green", "#7A9E2é"] {
            assert_eq!(parse_hex(typed), None, "{typed}");
        }
    }
}
