//! The bot's face, one of six drawings of open-bot-avatar (MIT, commit
//! `e10afe4`, <https://github.com/DominikScholz/open-bot-avatar>; its notice is
//! beside them in `assets/faces`), in its own colour on light and dark.

mod portrait;
pub(crate) use portrait::{saved, Portrait, Previews};
use rho_ui_mascot::Shape;
use std::{
    f32::consts::{PI, TAU},
    sync::Arc,
    time::Duration,
};

use bot_mascot_core::{
    Animator, AnimatorInput, AvatarState, PreparedAvatar, RenderOptions, StateInput,
};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, img, App, Global, IntoElement, ParentElement as _, Pixels, Rems, RenderImage, Rgba,
    Styled as _, Window,
};
use rho_ui_core::{session_list::BotDoes, BotFace};
use web_time::Instant;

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

pub(crate) fn face(face: impl Into<Portrait>, size: Rems) -> impl IntoElement {
    img(portrait::source(face.into(), size))
        .size(size)
        .flex_shrink_0()
}

/// The SVGs include the extrusion and a fixed pose. Their companion files
/// contain just the original outlines and eye positions, before projection.
fn original(face: BotFace) -> (Shape, &'static str, &'static str) {
    match face {
        BotFace::Cat => (
            Shape::Cat,
            include_str!("../../../assets/faces/cat.json"),
            "#f8a01c",
        ),
        BotFace::Bunny => (
            Shape::Bunny,
            include_str!("../../../assets/faces/bunny.json"),
            "#ec4899",
        ),
        BotFace::Cloud => (
            Shape::Cloud,
            include_str!("../../../assets/faces/cloud.json"),
            "#14b3a5",
        ),
        BotFace::Shield => (
            Shape::Shield,
            include_str!("../../../assets/faces/shield.json"),
            "#1f7cf2",
        ),
        BotFace::Sprout => (
            Shape::Sprout,
            include_str!("../../../assets/faces/sprout.json"),
            "#1fbf68",
        ),
        _ => (
            Shape::Chat,
            include_str!("../../../assets/faces/chat.json"),
            "#8b5cf6",
        ),
    }
}
fn eyes(face: BotFace) -> &'static str {
    if face == BotFace::Cat {
        "#1c1d21"
    } else {
        "#ffffff"
    }
}
fn bundled(face: Portrait) -> Option<(PreparedAvatar, &'static str)> {
    match face {
        Portrait::Original(of) => Some(drawing(of)),
        Portrait::Custom(_) => None,
    }
}

fn drawing(face: BotFace) -> (PreparedAvatar, &'static str) {
    let (_, source, color) = original(face);
    let def = serde_json::from_str(source).expect("bundled avatar definition");
    (
        PreparedAvatar::new(&def, None).expect("valid bundled face"),
        color,
    )
}

/// How often a mascot is drawn anew as it fades or its dots hop.
pub(crate) const TICK: Duration = Duration::from_nanos(1_000_000_000 / 30);
/// And how often its working face, whose motion is slow: that takes 1 to 3 ms
/// to paint, by the face, which three at 30 a second make a third of a core.
const FACE_TICK: Duration = Duration::from_nanos(1_000_000_000 / 15);
/// From one look of a mascot to the next.
const FADE: Duration = Duration::from_millis(180);
/// How long the dots stay at least, from when they start to come: until each
/// has hopped once. Fewer hops read as a flicker, and a reply that arrives
/// sooner is there to read all the same.
const DOTS_STAY: Duration = Duration::from_millis(720);

/// The dots hop one after another, then all rest.
const ROUND: Duration = Duration::from_millis(1100);
/// How long after the last dot the next one hops.
const APART: f32 = 0.12;
const RISES: f32 = 0.17;
const FALLS: f32 = 0.21;
/// How long a dot that landed is squashed.
const GIVES: f32 = 0.14;

/// How high a dot is over where it rests, from `0.` to `1.`, and how squashed,
/// `at` seconds after its round began.
fn hop(at: f32) -> (f32, f32) {
    let at = at.rem_euclid(ROUND.as_secs_f32());
    if at < RISES {
        (1. - (1. - at / RISES).powi(3), 0.)
    } else if at < RISES + FALLS {
        // Slower at the top, as anything thrown.
        (1. - ((at - RISES) / FALLS).powi(2), 0.)
    } else {
        let landed = (at - RISES - FALLS) / GIVES;
        (0., (landed.min(1.) * PI).sin())
    }
}

/// `since` in whole `tick`s.
fn whole(tick: Duration, since: Duration) -> Duration {
    let ticks = since.as_nanos() / tick.as_nanos();
    tick * u32::try_from(ticks).unwrap_or(u32::MAX)
}

/// How a mascot may move where it is drawn.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Motion {
    Moves,
    /// It keeps its pose, in a window in the background.
    Holds,
    /// Reduced motion.
    Still,
}

impl Motion {
    fn of(window: &Window, cx: &App) -> Self {
        if cx.reduce_motion() {
            Self::Still
        } else if window.is_visible() && window.is_window_active() {
            Self::Moves
        } else {
            Self::Holds
        }
    }
}

/// When the ticks of all mascots began. All are at once, however many move
/// and in whichever view, so they share a frame.
fn epoch(cx: &mut App) -> Instant {
    struct Epoch(Instant);
    impl Global for Epoch {}
    if !cx.has_global::<Epoch>() {
        cx.set_global(Epoch(cx.background_executor().now()));
    }
    cx.global::<Epoch>().0
}

/// The last tick, which is when a mascot is drawn as of: a frame comes some
/// time after its tick, and a pose by that would stutter.
pub(crate) fn last_tick(cx: &mut App) -> Instant {
    let (now, epoch) = (cx.background_executor().now(), epoch(cx));
    epoch + whole(TICK, now.saturating_duration_since(epoch))
}

/// How long until what is drawn `every` so often is next.
pub(crate) fn next_tick(every: Duration, cx: &mut App) -> Duration {
    let (now, epoch) = (cx.background_executor().now(), epoch(cx));
    let since = now.saturating_duration_since(epoch);
    (whole(every, since) + every).saturating_sub(since)
}

/// A bot's face that shows what the bot does: still at rest, moving at work,
/// and turned into three dots of its colour as it writes. The chat's live
/// line and the sidebar's row both draw this one.
pub(crate) struct Mascot {
    face: Portrait,
    drawing: Option<(PreparedAvatar, &'static str)>,
    working: portrait::Working,
    animator: Animator,
    began: Instant,
    /// What it fades from, and to since `turned`.
    from: BotDoes,
    does: BotDoes,
    turned: Instant,
    /// What the bot does, which it shows once the last look has stayed.
    next: BotDoes,
    /// Kit has no animated avatar. Only the raster on screen is kept; a view
    /// drawn again within a tick needn't make another.
    raster: Option<(Pose, Arc<RenderImage>)>,
}

/// All a raster shows.
#[derive(Clone, Copy, PartialEq)]
struct Pose {
    of: Portrait,
    side: u32,
    /// Since the mascot began, in whole [`FACE_TICK`]s; at rest under reduced motion.
    time: Option<Duration>,
    /// How much of the face shows, from `0.` to `1.`.
    face: f32,
    /// How much of the dots.
    dots: f32,
    rim: Option<[u8; 3]>,
    /// Since the dots came, while they show.
    hopped: Duration,
}

fn fade(since: Duration) -> f32 {
    let through = (since.as_secs_f32() / FADE.as_secs_f32()).min(1.);
    through * through * (3. - 2. * through)
}

impl Mascot {
    pub(crate) fn new(face: impl Into<Portrait>, does: BotDoes, now: Instant) -> Self {
        let face = face.into();
        Self {
            face,
            drawing: bundled(face),
            working: portrait::Working::default(),
            animator: Animator::new(),
            began: now,
            from: does,
            does,
            turned: now,
            next: does,
            raster: None,
        }
    }

    /// Shows `face` doing `does`.
    pub(crate) fn set(&mut self, face: impl Into<Portrait>, does: BotDoes) {
        let face = face.into();
        if self.face != face {
            self.face = face;
            self.drawing = bundled(face);
        }
        self.next = does;
    }

    /// How long it has turned to what it does.
    fn age(&self, now: Instant) -> Duration {
        now.saturating_duration_since(self.turned)
    }

    /// How far the last fade is, from `0.` to `1.`.
    fn shown(&self, now: Instant) -> f32 {
        fade(self.age(now))
    }

    /// Whether its dots came too lately to go.
    pub(crate) fn dots_stay(&self, now: Instant) -> bool {
        self.does == BotDoes::Types && self.age(now) < DOTS_STAY
    }

    fn follow(&mut self, motion: Motion, now: Instant) {
        if motion != Motion::Moves {
            (self.from, self.does) = (self.next, self.next);
            return;
        }
        let fades = self.age(now) < FADE;
        if self.next != self.does && !fades && !self.dots_stay(now) {
            (self.from, self.does, self.turned) = (self.does, self.next, now);
        }
    }

    /// How often it is to be drawn anew, while it moves.
    pub(crate) fn every(&self, window: &Window, cx: &mut App) -> Option<Duration> {
        if Motion::of(window, cx) != Motion::Moves {
            return None;
        }
        let now = last_tick(cx);
        let fades = self.age(now) < FADE || self.working.opacity(now) < 1.;
        match self.does {
            _ if fades || self.next != self.does => Some(TICK),
            BotDoes::Types => Some(TICK),
            BotDoes::Works => Some(FACE_TICK),
            BotDoes::Rests => None,
        }
    }

    /// How much of what it shows as it does `does`, from `0.` to `1.`.
    fn much(&self, does: BotDoes, now: Instant) -> f32 {
        match (self.does == does, self.from == does) {
            (true, true) => 1.,
            (true, false) => self.shown(now),
            (false, true) => 1. - self.shown(now),
            (false, false) => 0.,
        }
    }

    fn pose(&self, side: u32, motion: Motion, now: Instant) -> Pose {
        let time = match (motion, &self.raster) {
            (Motion::Still, _) => None,
            (Motion::Holds, Some((pose, _))) => pose.time,
            _ => {
                let since = now.saturating_duration_since(self.began);
                Some(whole(FACE_TICK, since))
            }
        };
        let dots = self.much(BotDoes::Types, now);
        Pose {
            of: self.face,
            side,
            time,
            face: self.much(BotDoes::Works, now),
            dots,
            rim: None,
            hopped: if dots > 0. && motion == Motion::Moves {
                self.age(now)
            } else {
                ROUND
            },
        }
    }

    /// The mascot, `size` tall and wide; the working one's ribbon hangs out.
    pub(crate) fn element(
        &mut self,
        size: Rems,
        window: &mut Window,
        cx: &mut App,
    ) -> impl IntoElement {
        let (now, motion) = (last_tick(cx), Motion::of(window, cx));
        self.follow(motion, now);
        let drawn = portrait::side(size, window);
        let mut pose = self.pose(drawn, motion, now);
        if pose.dots > 0. {
            let [r, g, b, _] = bytes(cx.theme().background.into());
            pose.rim = rho_ui_core::contrast::edge(pose.of.look().body, [r, g, b]);
        }
        let rests = self.much(BotDoes::Rests, now);
        let margin = size.0 * (real(pose.margin()) / real(pose.side));
        let moving = match (self.face, motion) {
            (Portrait::Custom(look), Motion::Holds) if pose.face > 0. => self.working.held(look),
            (Portrait::Custom(look), Motion::Moves)
                if self.does == BotDoes::Works || pose.face > 0. =>
            {
                self.working
                    .frame(look, drawn, pose.time.unwrap_or_default(), window, cx)
            }
            (Portrait::Custom(_), Motion::Moves) if self.does == BotDoes::Types => {
                self.working.pause(window);
                None
            }
            _ => {
                self.working.clear(window);
                None
            }
        };
        let custom = self.drawing.is_none();
        let opacity = if custom && moving.is_none() {
            0.
        } else {
            pose.face.min(self.working.opacity(now))
        };
        let rests = rests + (pose.face - opacity);
        let raster =
            ((!custom && pose.face > 0.) || pose.dots > 0.).then(|| self.paint(pose, window));
        let bob = match moving.as_ref().map(|(at, _)| *at).or(pose.time) {
            Some(time) => (1. - (time.as_secs_f32() / 1.2 * TAU).cos()) / 2.,
            None => 0.,
        };
        div()
            .relative()
            .size(size)
            .flex_shrink_0()
            .when(custom || rests > 0., |all| {
                all.child(
                    img(portrait::source(self.face, size))
                        .absolute()
                        .size_full()
                        .opacity(rests),
                )
            })
            .children(
                moving
                    .map(|(_, frame)| (frame, opacity))
                    .into_iter()
                    .chain(raster.map(|frame| (frame, 1.)))
                    .map(|(raster, opacity)| {
                        img(raster)
                            .opacity(opacity)
                            .absolute()
                            .top(Rems(size.0 * -0.107 * bob * opacity))
                            .left(Rems(-margin))
                            .h(size)
                            .w(Rems(size.0 + 2. * margin))
                    }),
            )
    }

    fn paint(&mut self, pose: Pose, window: &mut Window) -> Arc<RenderImage> {
        if let Some((_, raster)) = self.raster.as_ref().filter(|(last, _)| *last == pose) {
            return Arc::clone(raster);
        }
        let raster = pose.paint(&mut self.animator, self.drawing.as_ref());
        if let Some((_, last)) = self.raster.replace((pose, Arc::clone(&raster))) {
            let _ = window.drop_image(last);
        }
        raster
    }

    pub(crate) fn release(&mut self, cx: &mut App) {
        self.working.release(cx);
        if let Some((_, raster)) = self.raster.take() {
            cx.drop_image(raster, None);
        }
    }
}

fn real(pixels: u32) -> f32 {
    Pixels::from(pixels).into()
}

/// `color`'s red, green, blue and alpha.
fn bytes(color: Rgba) -> [u8; 4] {
    u32::from(color).to_be_bytes()
}

impl Pose {
    // The working ribbon reaches 11 pixels past an 84-pixel face on either side.
    fn margin(&self) -> u32 {
        self.side.div_ceil(6)
    }

    fn paint(
        &self,
        animator: &mut Animator,
        drawing: Option<&(PreparedAvatar, &'static str)>,
    ) -> Arc<RenderImage> {
        let (width, side) = (self.side + 2 * self.margin(), self.side);
        let mut pixels = image::RgbaImage::new(width, side);
        if let Some((avatar, color)) = drawing.filter(|_| self.face > 0.) {
            self.paint_face(&mut pixels, animator, avatar, color);
        }
        if self.dots > 0. {
            let [r, g, b] = self.of.look().body;
            self.paint_dots(&mut pixels, gpui_kit::rgb(u32::from_be_bytes([0, r, g, b])));
        }
        Arc::new(RenderImage::new([image::Frame::new(pixels)]))
    }

    fn paint_face(
        &self,
        pixels: &mut image::RgbaImage,
        animator: &mut Animator,
        avatar: &PreparedAvatar,
        color: &str,
    ) {
        let side = self.side;
        let time = self.time.unwrap_or_default().as_secs_f64();
        let still = self.time.is_none();
        let state = Some(StateInput::BuiltIn(AvatarState::Working));
        let step = animator.step(&AnimatorInput {
            now: 1000. * time,
            state: state.clone(),
            mood: None,
            motion: None,
            target: None,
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
            color: Some(color.into()),
            eye_color: Some(
                eyes(match self.of {
                    Portrait::Original(face) => face,
                    Portrait::Custom(_) => unreachable!(),
                })
                .into(),
            ),
            ..RenderOptions::default()
        });
        let width = pixels.width();
        let unit = 100. / f64::from(side);
        let left = -f64::from(self.margin()) * unit;
        let pixmap = bot_mascot_render::paint_flat_frame(
            &frame,
            width,
            side,
            left,
            0.,
            f64::from(width) * unit,
        );
        // tiny-skia paints premultiplied RGBA; GPUI takes straight BGRA.
        for (dest, src) in pixels.pixels_mut().zip(pixmap.pixels()) {
            let c = src.demultiply();
            let [_, _, _, alpha] = bytes(Rgba {
                a: f32::from(c.alpha()) / 255. * self.face,
                ..Rgba::default()
            });
            *dest = image::Rgba([c.blue(), c.green(), c.red(), alpha]);
        }
    }

    /// Over the face that fades. In the raster, as GPUI snaps the shapes it
    /// draws itself to whole pixels, and a hop is only a few high.
    fn paint_dots(&self, pixels: &mut image::RgbaImage, color: Rgba) {
        let side = real(self.side);
        let rim = self
            .rim
            .map(|[r, g, b]| gpui_kit::rgb(u32::from_be_bytes([0, r, g, b])));
        let radius = side * 0.1 * (0.6 + 0.4 * self.dots);
        for (dot, at) in [-0.3, 0., 0.3].into_iter().zip([0., 1., 2.]) {
            let at = self.hopped.as_secs_f32() - at * APART;
            let (high, squash) = if at < 0. { (0., 0.) } else { hop(at) };
            let (wide, tall) = (radius * (1. + 0.12 * squash), radius * (1. - 0.18 * squash));
            let x = real(pixels.width()) / 2. + dot * side;
            // It gives from the top: its foot stays where it lands.
            let y = side * (0.7 - 0.28 * high) - tall;
            for (px, py, dest) in pixels.enumerate_pixels_mut() {
                let (dx, dy) = (real(px) + 0.5 - x, real(py) + 0.5 - y);
                if dx.abs() > wide + 1. || dy.abs() > tall + 1. {
                    continue;
                }
                let edge = (1. - (dx / wide).hypot(dy / tall)) * wide.min(tall) + 0.5;
                let over = edge.clamp(0., 1.) * self.dots;
                if over <= 0. {
                    continue;
                }
                // The outer coverage is unchanged. One pixel in, only the
                // original body color contributes to the dot.
                let color = rim.map_or(color, |rim| {
                    rim.blend(Rgba {
                        a: (edge - 1.).clamp(0., 1.),
                        ..color
                    })
                });
                let [blue, green, red, alpha] = dest.0.map(|part| f32::from(part) / 255.);
                let under = alpha * (1. - over);
                let mix = |new, old| (new * over + old * under) / (over + under);
                let [red, green, blue, alpha] = bytes(Rgba {
                    r: mix(color.r, red),
                    g: mix(color.g, green),
                    b: mix(color.b, blue),
                    a: over + under,
                });
                *dest = image::Rgba([blue, green, red, alpha]);
            }
        }
    }
}

/// `face` at work, `ticks` after it began.
#[cfg(test)]
fn working(of: BotFace, ticks: u32, side: u32) -> Pose {
    Pose {
        of: of.into(),
        side,
        time: Some(TICK * ticks),
        face: 1.,
        dots: 0.,
        rim: None,
        hopped: ROUND,
    }
}

/// An SVG can display in the picker but have eye dimensions outside the
/// animator's range, as Chat did. Check the first working frame of each.
#[test]
fn every_bot_face_can_work() {
    for (face, name) in FACES {
        let image = working(face, 0, 28).paint(&mut Animator::new(), Some(&drawing(face)));
        let pixels = image.as_bytes(0).expect("first frame");
        assert!(
            pixels.as_chunks::<4>().0.iter().any(|p| p[3] == 255),
            "{name}"
        );
    }
}

/// Chat's first turn used to cut the ribbon off at both sides of the face.
#[test]
fn working_ribbon_extends_past_the_face() {
    let mut animator = Animator::new();
    let chat = drawing(BotFace::Chat);
    working(BotFace::Chat, 0, 56).paint(&mut animator, Some(&chat));
    let image = working(BotFace::Chat, 82, 56).paint(&mut animator, Some(&chat));
    let width = usize::from(image.size(0).width);
    let margin = (width - 56) / 2;
    let pixels = image.as_bytes(0).unwrap().as_chunks::<4>().0;
    let painted = |x| pixels.iter().skip(x).step_by(width).any(|p| p[3] != 0);
    assert!((0..margin).any(painted));
    assert!((width - margin..width).any(painted));
    assert!(!painted(0) && !painted(width - 1));
}

/// A reply that takes only a moment doesn't make the mascot flicker, and one
/// that ends while the window is away has no dots left to show.
#[test]
fn the_dots_stay_until_each_has_hopped() {
    use BotDoes::{Types, Works};
    let start = Instant::now();
    let at = |ms| start + Duration::from_millis(ms);
    let mut mascot = Mascot::new(BotFace::Cat, BotDoes::Works, start);
    let mut shows = |does, motion, ms| {
        mascot.set(BotFace::Cat, does);
        mascot.follow(motion, at(ms));
        mascot.does
    };
    assert_eq!(shows(Types, Motion::Moves, 1000), Types);
    assert_eq!(shows(Works, Motion::Moves, 1050), Types);
    assert_eq!(shows(Works, Motion::Moves, 1700), Types);
    assert_eq!(shows(Works, Motion::Moves, 1720), Works);
    assert_eq!(shows(Types, Motion::Moves, 3000), Types);
    assert_eq!(shows(Works, Motion::Holds, 3010), Works);
}

/// Whatever else is drawn between, as a reply that streams: painting a face
/// takes most of a mascot's time.
#[test]
fn a_face_is_painted_once_a_tick() {
    let start = Instant::now();
    let mascot = Mascot::new(BotFace::Cat, BotDoes::Works, start);
    let pose = |ticks| mascot.pose(48, Motion::Moves, start + TICK * ticks);
    assert!(pose(20) == pose(21));
    assert!(pose(21) != pose(22));
}

/// A custom finish used to show the preceding pose, even if the painter
/// had finished drawing it long before the next tick.
#[test]
#[expect(clippy::disallowed_methods, reason = "the test sizes its window")]
fn custom_flat_keeps_up_with_the_original() {
    use gpui_kit::{px, size, AppContext as _, Context, HeadlessAppContext, Render};
    struct Pair([Mascot; 2]);
    impl Render for Pair {
        fn render(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
            div().flex().children(self.0.iter_mut().map(|face| {
                div()
                    .size(px(80.))
                    .flex()
                    .justify_center()
                    .items_center()
                    .child(face.element(Rems(3.), window, cx))
            }))
        }
    }
    let mut cx = HeadlessAppContext::with_platform(
        crate::ui_tests::text_system(),
        Arc::new(crate::Assets),
        crate::ui_tests::headless_renderer,
    );
    cx.update(gpui_kit::init);
    let window = cx
        .open_window(size(px(160.), px(80.)), |_, cx| {
            let chat = Portrait::Original(BotFace::Chat);
            let start = last_tick(cx);
            cx.new(|_| {
                Pair(
                    [chat, Portrait::Custom(chat.look())]
                        .map(|face| Mascot::new(face, BotDoes::Works, start)),
                )
            })
        })
        .expect("open a window")
        .into();
    cx.update_window(window, |_, window, _| window.activate_window())
        .unwrap();
    let mut frames = Vec::new();
    for tick in 0..8 {
        cx.run_until_parked();
        cx.update_window(window, |_, window, _| window.refresh())
            .unwrap();
        cx.run_until_parked();
        if tick >= 6 {
            let shot = cx.capture_screenshot(window).unwrap();
            for row in shot.rows() {
                let pixels: Vec<_> = row.collect();
                let (left, right) = pixels.split_at(pixels.len() / 2);
                assert!(left == right, "both faces show the same pose");
            }
            frames.push(shot);
        }
        cx.advance_clock(FACE_TICK);
    }
    assert!(frames[0] != frames[1], "the faces are moving");
}
