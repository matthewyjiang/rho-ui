//! Bot portraits in straight RGBA8, with no window system or GPU.
use bot_mascot_core::{
    render::mat_mul, AvatarDefinition, AvatarDetail, AvatarFrame, AvatarState, FrameShape,
    PreparedAvatar, RenderOptions, ViewRotation,
};
use bot_mascot_cpu::{self as cpu, glass::GlassStyle};
use bot_mascot_render::{blit, flat, soft};
use std::time::Duration;
use tiny_skia::{Pixmap, Transform};

mod palette;
#[cfg(feature = "discord-png")]
mod picture;

pub use palette::{automatic_eyes, BODIES, EYES};
#[cfg(feature = "discord-png")]
pub use picture::discord_png;

macro_rules! choices {
    ($name:ident { $($variant:ident: $id:literal),+ $(,)? }) => {
        #[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
        #[doc=stringify!($name)]
        pub enum $name { $(#[doc=$id] $variant),+ }
        impl $name {
            /// Choices in palette order.
            pub const ALL: &'static [Self] = &[$(Self::$variant),+];
            /// Unknown ids come from newer clients.
            pub fn from_id(id: &str) -> Option<Self> {
                Self::ALL.iter().copied().find(|v| v.id() == id)
            }
            /// The saved spelling.
            pub const fn id(self) -> &'static str {
                match self { $(Self::$variant => $id),+ }
            }
        }
    };
}
choices!(Material {
    Flat: "flat",
    Soft: "soft",
    Matte: "matte",
    Fluffy: "fluffy",
    Metal: "metal",
    Glass: "glass"
});
impl Material {
    /// Raster size for a working icon. Scale to the original layout size, including
    /// the ribbon margins. Keep stills and editor previews at full resolution.
    #[must_use]
    pub fn motion_side(self, side: u32) -> u32 {
        match self {
            Self::Fluffy | Self::Metal | Self::Glass => side.min(64),
            Self::Flat | Self::Soft | Self::Matte => side,
        }
    }
}

macro_rules! shapes {
    ($($folder:literal => {$($shape:ident:$id:literal),+}),+) => {
        choices!(Shape { $($($shape:$id,)+)+ });
        impl Shape {
            fn definition(self) -> AvatarDefinition {
                let json = match self {
                    $($(Self::$shape => include_str!(concat!("../../../", $folder, "/", $id, ".json")),)+)+
                };
                serde_json::from_str(json).expect("bundled face")
            }
        }
    };
}
shapes!(
    "assets/faces" => {
        Chat: "chat", Cat: "cat", Bunny: "bunny", Cloud: "cloud", Shield: "shield", Sprout: "sprout"
    },
    "vendor/bot-mascot-render/gallery" => {
        Ghost: "ghost", Star: "star", Bear: "bear", Rocket: "rocket", Egg: "egg",
        Brain: "brain", Book: "book", Bull: "bull", Dog: "dog", Penguin: "penguin"
    }
);

/// Red, green and blue in sRGB.
pub type Rgb = [u8; 3];
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
/// A saved portrait, independent of pose.
pub struct Look {
    /// Outline and markings.
    pub shape: Shape,
    /// Surface finish.
    pub material: Material,
    /// Base colour.
    pub body: Rgb,
    /// Eye colour.
    pub eyes: Rgb,
    /// Extrusion in model units (3 to 8).
    pub depth: u8,
}
/// A complete raster with a transparent background.
#[derive(Debug)]
pub struct Frame {
    /// Pixels per row, including any ribbon margin.
    pub width: u32,
    /// Number of rows.
    pub height: u32,
    /// Straight RGBA8 in row order.
    pub rgba: Vec<u8>,
}
fn hex([r, g, b]: Rgb) -> String {
    format!("#{r:02x}{g:02x}{b:02x}")
}

/// A full quality square portrait at rest. Cache by look and pixel size.
/// # Panics
/// If `side` is zero or too large for a pixmap.
#[must_use]
pub fn still(look: &Look, side: u32) -> Frame {
    Prepared::new(look.shape, look.material, look.depth, side).still(look.body, look.eyes)
}

/// Still geometry for one shape, finish, depth and raster size. Reuse across colour changes.
#[derive(Debug)]
pub struct Prepared(Painter);

impl Prepared {
    /// Prepare off the UI thread, once per combination.
    #[must_use]
    pub fn new(shape: Shape, material: Material, depth: u8, side: u32) -> Self {
        Self(Painter::new(
            shape,
            material,
            depth,
            side,
            cpu::Quality::Still,
            Tint::Body,
        ))
    }

    /// Render a full quality portrait with these colours, just like [`still`].
    pub fn still(&mut self, body: Rgb, eyes: Rgb) -> Frame {
        self.0.colours(body, eyes);
        finish_portrait(self.0.draw(None), body)
    }
}

/// Prepared geometry and animation for one working portrait.
#[derive(Debug)]
pub struct Moving(Painter, Rgb);

struct Painter {
    side: u32,
    avatar: PreparedAvatar,
    options: RenderOptions,
    surface: Surface,
}
impl std::fmt::Debug for Painter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Painter")
            .field("side", &self.side)
            .finish_non_exhaustive()
    }
}
#[derive(Clone, Copy)]
enum Tint {
    Body,
    #[cfg(test)]
    Upstream,
}

enum Surface {
    Flat,
    Soft {
        path: String,
        tint: Tint,
        sprite: Vec<u8>,
    },
    Coat(Box<cpu::Look>),
    Lens(Box<cpu::CpuGlass>),
}
impl Moving {
    /// Prepare once per look and size, off the UI thread. For a working icon
    /// pass [`Material::motion_side`] as `side`.
    #[must_use]
    pub fn new(look: Look, side: u32) -> Self {
        let mut painter = Painter::new(
            look.shape,
            look.material,
            look.depth,
            side,
            cpu::Quality::Moving,
            Tint::Body,
        );
        painter.colours(look.body, look.eyes);
        Self(painter, look.body)
    }
    /// Draw at absolute time since work began. Skipping ticks does not change the pose.
    /// Includes a sixth of the side on either flank.
    /// # Panics
    /// If the chosen size cannot form a nonempty pixmap.
    pub fn frame(&mut self, elapsed: Duration) -> Frame {
        finish_portrait(self.0.draw(Some(elapsed)), self.1)
    }
}

impl Painter {
    fn new(
        shape: Shape,
        material: Material,
        depth: u8,
        side: u32,
        quality: cpu::Quality,
        tint: Tint,
    ) -> Self {
        let def = shape.definition();
        let avatar = PreparedAvatar::new(&def, Some(depth.into())).expect("bundled face");
        let mut options = RenderOptions::default();
        let surface = match material {
            Material::Flat => Surface::Flat,
            Material::Soft => {
                options.view = Some(ViewRotation { yaw: 0., pitch: 0. });
                Surface::Soft {
                    path: def.body.path,
                    tint,
                    sprite: Vec::new(),
                }
            }
            Material::Fluffy | Material::Matte => Surface::Coat(Box::new(cpu::Look::new(
                &avatar,
                material == Material::Matte,
                side,
                quality,
            ))),
            Material::Metal | Material::Glass => Surface::Lens(Box::new(cpu::CpuGlass::new(
                avatar.clone(),
                side,
                options.detail,
                if material == Material::Metal {
                    GlassStyle::Metal
                } else {
                    GlassStyle::Glass {
                        tint: matches!(tint, Tint::Body),
                    }
                },
            ))),
        };
        Self {
            side,
            avatar,
            options,
            surface,
        }
    }
    fn colours(&mut self, body: Rgb, eyes: Rgb) {
        let color = hex(body);
        self.options.eye_color = Some(hex(eyes));
        if self.options.color.as_ref() == Some(&color) {
            return;
        }
        if let Surface::Soft {
            path,
            tint,
            sprite: rgba,
        } = &mut self.surface
        {
            let mut sprite = soft::soft_sprite(
                path,
                &color,
                &soft::SoftMaterial::default(),
                soft::SPRITE_SIZE,
                270.,
            )
            .expect("bundled outline");
            if matches!(tint, Tint::Body) {
                for pixel in sprite.data.as_chunks_mut::<4>().0 {
                    for (c, b) in pixel[..3].iter_mut().zip(body) {
                        *c = u8::try_from((3 * u16::from(*c) + u16::from(b)) / 4)
                            .expect("weighted byte");
                    }
                }
            }
            *rgba = sprite.premultiplied();
        }
        self.options.color = Some(color);
    }
    fn draw(&mut self, elapsed: Option<Duration>) -> Frame {
        let side = self.side;
        let margin = if elapsed.is_some() {
            side.div_ceil(6)
        } else {
            0
        };
        let width = side + 2 * margin;
        let options = &mut self.options;
        if let Some(elapsed) = elapsed {
            let time = elapsed.as_secs_f64();
            options.state = Some(AvatarState::Working.into());
            options.time = Some(time);
            options.state_age = Some(time);
        } else {
            options.reduced_motion = true;
        }
        let frame = self.avatar.frame(options);

        let scale = f64::from(side) / 100.;
        let coat = match &mut self.surface {
            Surface::Lens(lens) => Some(lens.body(&frame, options, scale, elapsed.is_some())),
            Surface::Coat(coat) => {
                let paint = self.avatar.paint(&frame);
                let (volume, _) = self.avatar.surface(AvatarDetail::Full);
                Some(coat.coat(&frame, &volume.eye_z, paint.as_ref()))
            }
            _ => None,
        };
        let pixmap = match &self.surface {
            Surface::Flat => flat::paint_flat_frame(
                &frame,
                width,
                side,
                -f64::from(margin) / scale,
                0.,
                f64::from(width) / scale,
            ),
            Surface::Soft { sprite, .. } => compose(&frame, side, margin, sprite, None),
            _ => {
                let coat = coat.as_ref().expect("shaded surface");
                compose(&frame, side, margin, &coat.rgba, Some(coat))
            }
        };
        let rgba = pixmap
            .pixels()
            .iter()
            .flat_map(|p| {
                let c = p.demultiply();
                [c.red(), c.green(), c.blue(), c.alpha()]
            })
            .collect();
        Frame {
            width,
            height: side,
            rgba,
        }
    }
}

fn compose(
    frame: &AvatarFrame,
    side: u32,
    margin: u32,
    sprite: &[u8],
    coat: Option<&cpu::Coat>,
) -> Pixmap {
    let mut pixels = Pixmap::new(side + 2 * margin, side).expect("valid portrait size");
    let scale = f64::from(side) / 100.;
    let left = -f64::from(margin);
    let transform = |matrix| flat::matrix_to_skia(mat_mul(frame.root, matrix), scale, left, 0.);
    let ink = flat::hex_to_sk_color(&frame.ink, "#ffffff");
    let mut painted = false;
    for shape in &frame.shapes {
        match shape {
            FrameShape::Slice { .. } if !painted => {
                painted = true;
                let (edge, tf) = if let Some(c) = coat {
                    let r = c.radius * frame.surface.scale;
                    let step = real(2. * r / f64::from(c.size));
                    let place = Transform::from_translate(real(c.cx - r), real(c.cy - r))
                        .pre_scale(step, step);
                    (
                        c.size,
                        flat::matrix_to_skia(frame.root, scale, left, 0.).pre_concat(place),
                    )
                } else {
                    let edge = u32::try_from(soft::SPRITE_SIZE).expect("sprite edge");
                    let step = real(100. / f64::from(edge));
                    (edge, transform(frame.body_matrix).pre_scale(step, step))
                };
                blit::blit_bilinear(&mut pixels, sprite, edge, tf);
            }
            FrameShape::Eye { matrix, mark, .. } if coat.is_none() => {
                flat::paint_eye_on_pixmap(&mut pixels, mark, ink, transform(*matrix));
            }
            FrameShape::Paint {
                matrix,
                loops,
                fill,
                ..
            } if coat.is_none() => {
                flat::paint_loops_on_pixmap(&mut pixels, loops, fill, transform(*matrix));
            }
            FrameShape::Ribbon {
                d,
                matrix,
                gradient,
                points,
                ..
            } => flat::paint_ribbon_on_pixmap(&mut pixels, d, points, gradient, transform(*matrix)),
            _ => {}
        }
    }
    pixels
}
#[expect(
    clippy::cast_possible_truncation,
    clippy::as_conversions,
    reason = "tiny-skia transforms use single precision"
)]
fn real(v: f64) -> f32 {
    v as f32
}
// Neutral, one-pixel contrast only for bodies that disappear on black or white.
fn finish_portrait(mut frame: Frame, body: Rgb) -> Frame {
    let grey = if body.iter().all(|&c| c < 68) {
        68
    } else if body.iter().all(|&c| c > 205) {
        205
    } else {
        return frame;
    };
    let width = usize::try_from(frame.width).expect("pixel width");
    // Glass interiors have at least 28% opacity. Trace the 25% silhouette.
    let inside: Vec<_> = frame
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .map(|p| p[3] >= 64)
        .collect();

    for (i, pixel) in frame.rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        if !inside[i] {
            continue;
        }
        let edge = i < width
            || i + width >= inside.len()
            || i % width == 0
            || i % width == width - 1
            || [i - 1, i + 1, i - width, i + width]
                .iter()
                .any(|&j| !inside[j]);
        if edge {
            pixel[..3].fill(grey);
        }
    }
    frame
}

#[cfg(test)]
mod tests;
