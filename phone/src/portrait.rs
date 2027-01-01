//! Bot portraits. Only the fixed Working line asks for motion.
mod power;

use nsh_core::{element::ImageSrc, prelude::*};
use rho_mobile_core::{BotFace, MascotAnimator, MascotFrame, bot_face_still};
use rho_ui_mascot::{Look, Material, Moving, Shape};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::{sync::oneshot, task::spawn_blocking};

const SIDE: u32 = 96;
const TICK: Duration = Duration::from_millis(40);

#[derive(Clone, Copy, PartialEq, Eq, Hash, Default)]
pub(crate) struct Portrait {
    face: BotFace,
    look: Option<Look>,
}

impl Portrait {
    pub(crate) fn from_bot(face: BotFace, look: Option<&rho_mobile_core::BotLook>) -> Self {
        Self::new(face, look.and_then(custom))
    }

    fn new(face: BotFace, look: Option<Look>) -> Self {
        Self {
            face,
            look: look.filter(|l| (3..=8).contains(&l.depth)),
        }
    }

    /// The color of the bot's body, as the desktop draws its typing dots.
    pub(crate) fn body(self) -> AdaptiveColor {
        let [r, g, b] = self.look.unwrap_or_else(|| original(self.face)).body;
        let color = u32::from_be_bytes([0, r, g, b]);
        AdaptiveColor::rgb(color, color)
    }

    async fn rest(self, layers: Layers, side: u32, working: bool) {
        let Some(look) = self.look else {
            let face = self.face;
            if working {
                let paint = move || MascotAnimator::new().frame(face, 0., false, side, true);
                if let Ok(frame) = layers.paint(paint).await {
                    layers.show(source(frame)).await;
                }
            } else if let Some(src) = layers.kept((self, Pose::Still(side))) {
                layers.show(src).await;
            } else if let Ok(src) = layers
                .paint(move || encoded(&bot_face_still(face, side)))
                .await
            {
                layers.keep((self, Pose::Still(side)), src).await;
            }
            return;
        };
        if let Some(src) = layers.kept((self, Pose::Still(side))) {
            layers.show(src).await;
            return;
        }
        if look.material != Material::Flat {
            let flat = Look {
                material: Material::Flat,
                ..look
            };
            if let Some(src) = render(layers, flat, side).await {
                layers.show(src.into()).await;
            }
        }
        if let Some(src) = render(layers, look, side).await {
            layers.keep((self, Pose::Still(side)), src).await;
        }
    }
}

/// The look of one of the six faces.
pub(crate) fn original(face: BotFace) -> Look {
    let (shape, body) = match face {
        BotFace::Chat => (Shape::Chat, [0x8b, 0x5c, 0xf6]),
        BotFace::Cat => (Shape::Cat, [0xf8, 0xa0, 0x1c]),
        BotFace::Bunny => (Shape::Bunny, [0xec, 0x48, 0x99]),
        BotFace::Cloud => (Shape::Cloud, [0x14, 0xb3, 0xa5]),
        BotFace::Shield => (Shape::Shield, [0x1f, 0x7c, 0xf2]),
        BotFace::Sprout => (Shape::Sprout, [0x1f, 0xbf, 0x68]),
    };
    Look {
        shape,
        material: Material::Flat,
        body,
        eyes: rho_ui_mascot::automatic_eyes(body, Material::Flat),
        depth: 6,
    }
}

/// A picture of a portrait that never changes.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Pose {
    Still(u32),
    /// Where the Working line's motion starts.
    Start,
}

fn custom(look: &rho_mobile_core::BotLook) -> Option<Look> {
    fn color(value: &str) -> Option<[u8; 3]> {
        let hex = value.strip_prefix('#')?;
        let [_, r, g, b] = u32::from_str_radix(hex, 16).ok()?.to_be_bytes();
        (hex.len() == 6).then_some([r, g, b])
    }
    Some(Look {
        shape: Shape::from_id(&look.shape)?,
        material: Material::from_id(&look.material).unwrap_or(Material::Flat),
        body: color(&look.body)?,
        eyes: color(&look.eyes)?,
        depth: look.depth,
    })
}

type Cache = Stored<HashMap<(Portrait, Pose), ImageSrc>>;

pub(crate) fn install(sessions: Signal<rho_mobile_core::SessionListing>) {
    let cache: Cache = stored(HashMap::new());
    provide_context(cache);
    effect(move || {
        let active: HashSet<_> = sessions.with(|list| {
            list.rows
                .iter()
                .filter_map(|row| {
                    let Some(rho_mobile_core::ListBotKind::Chat {
                        look: Some(look), ..
                    }) = &row.bot
                    else {
                        return None;
                    };
                    custom(look)
                })
                .collect()
        });
        cache.with(|images| {
            // There are only a few faces, but any number of looks.
            images
                .retain(|(portrait, _), _| portrait.look.is_none_or(|look| active.contains(&look)));
        });
    });
}

pub(crate) fn still(side: u32, portrait: impl Fn() -> Portrait + 'static) -> impl IntoElement {
    let portrait = computed(portrait);
    let layers = Layers::new((portrait.get_untracked(), Pose::Still(side)));
    effect(move || {
        let task = spawn(portrait.get().rest(layers, side, false));
        cleanup(move || task.cancel());
    });
    layers.view()
}

async fn render(layers: Layers, look: Look, side: u32) -> Option<String> {
    let paint = move || {
        let frame = rho_ui_mascot::still(&look, side);
        crate::images::still(frame.width, frame.height, &frame.rgba)
    };
    layers.paint(paint).await.ok()
}

fn encoded(frame: &MascotFrame) -> String {
    crate::images::still(frame.width, frame.height, &frame.rgba)
}

fn source(frame: MascotFrame) -> ImageSrc {
    ImageSrc::rgba(frame.width, frame.height, frame.rgba)
}

pub(crate) fn working(
    portrait: impl Fn() -> Portrait + Copy + 'static,
    shown: impl Fn() -> bool + Copy + 'static,
) -> impl IntoElement {
    let started = Instant::now();
    let saver = power::saver();
    let layers = Layers::new((untracked(portrait), Pose::Start));
    effect(move || {
        let portrait = portrait();
        if !shown() {
            return;
        }
        let still = reduce_motion() || saver.get();
        let task = spawn(async move {
            if still {
                portrait.rest(layers, SIDE, true).await;
            } else {
                animate(layers, portrait, started).await;
            }
        });
        cleanup(move || task.cancel());
    });
    let side = move || {
        portrait()
            .look
            .map_or(SIDE, |look| look.material.motion_side(SIDE))
    };
    view().label("Working").child(
        view()
            .h(px(32.))
            .w(move || {
                let side = side();
                px(32. * (side + 2 * side.div_ceil(6)) as f32 / side as f32)
            })
            .child(layers.view()),
    )
}

async fn animate(layers: Layers, portrait: Portrait, started: Instant) {
    let start = (portrait, Pose::Start);
    let fresh = layers.kept(start).is_none();
    let Ok((mut draw, first)) = layers
        .paint(move || {
            let mut draw = painter(portrait);
            let first = fresh.then(|| encoded(&draw(Duration::ZERO)));
            (draw, first)
        })
        .await
    else {
        return;
    };
    if let Some(first) = first {
        layers
            .cache
            .with(|images| images.insert(start, first.into()));
    }
    loop {
        let next = Instant::now() + TICK;
        let Ok((renderer, frame)) = layers
            .paint(move || {
                let frame = draw(started.elapsed());
                (draw, frame)
            })
            .await
        else {
            return;
        };
        draw = renderer;
        layers.show(source(frame)).await;
        timer(next.saturating_duration_since(Instant::now())).await;
    }
}

fn painter(portrait: Portrait) -> impl FnMut(Duration) -> MascotFrame {
    let mut moving = portrait
        .look
        .map(|look| Moving::new(look, look.material.motion_side(SIDE)));
    let legacy = MascotAnimator::new();
    move |elapsed: Duration| {
        if let Some(renderer) = &mut moving {
            let f = renderer.frame(elapsed);
            MascotFrame {
                width: f.width,
                height: f.height,
                rgba: f.rgba,
            }
        } else {
            legacy.frame(portrait.face, elapsed.as_secs_f64(), false, SIDE, false)
        }
    }
}

// A source assignment clears UIImageView. Keep the displayed image mounted
// while its replacement loads. NSH reports no source ID, so key each request
// to its own native node, including after a cancelled load.
#[derive(Clone, Copy)]
pub(crate) struct Layers {
    cache: Cache,
    worker: Stored<Arc<tokio::sync::Mutex<()>>>,
    front: Signal<u64>,
    frames: Signal<Vec<(u64, ImageSrc)>>,
    completion: Stored<Option<oneshot::Sender<bool>>>,
}

impl Layers {
    /// Keeps nothing for other views.
    pub(crate) fn empty() -> Self {
        Self {
            cache: stored(HashMap::new()),
            worker: stored(Arc::default()),
            front: signal(0),
            frames: signal(Vec::new()),
            completion: stored(None),
        }
    }

    /// Shows `first` from the start if it was painted before.
    fn new(first: (Portrait, Pose)) -> Self {
        let cache = use_context::<Cache>().unwrap_or_else(|| stored(HashMap::new()));
        let first = cache.with(|images| images.get(&first).cloned());
        Self {
            cache,
            worker: stored(Arc::default()),
            front: signal(u64::from(first.is_some())),
            frames: signal(first.map(|src| (1, src)).into_iter().collect()),
            completion: stored(None),
        }
    }

    fn kept(self, key: (Portrait, Pose)) -> Option<ImageSrc> {
        self.cache.with(|images| images.get(&key).cloned())
    }

    async fn keep(self, key: (Portrait, Pose), picture: String) {
        let src = ImageSrc::from(picture);
        self.cache.with(|images| images.insert(key, src.clone()));
        self.show(src).await;
    }

    // Cancelling the waiting task cannot interrupt a CPU draw. Keep its permit
    // inside the worker until it returns, even across a change of look.
    async fn paint<T: Send + 'static>(
        self,
        draw: impl FnOnce() -> T + Send + 'static,
    ) -> Result<T, tokio::task::JoinError> {
        let permit = self.worker.with(|gate| gate.clone()).lock_owned().await;
        spawn_blocking(move || {
            let _permit = permit;
            draw()
        })
        .await
    }

    pub(crate) async fn show(self, src: ImageSrc) {
        let shown = |frames: &Vec<(u64, ImageSrc)>| matches!(frames.as_slice(), [(id, last)] if *last == src && *id == self.front.get_untracked());
        if self.frames.with_untracked(shown) {
            return;
        }
        let (send, receive) = oneshot::channel();
        self.completion.with(|slot| *slot = Some(send));
        let id = self
            .frames
            .with_untracked(|frames| frames.last().map_or(1, |(n, _)| n + 1));
        self.frames.update(|frames| {
            frames.retain(|(n, _)| *n == self.front.get_untracked());
            frames.push((id, src));
        });
        if receive.await == Ok(true) {
            self.front.set(id);
        }
    }

    pub(crate) fn view(self) -> impl IntoElement {
        view().size_full().child(each(
            self.frames,
            |(id, _)| *id,
            move |item, _| {
                let (id, src) = item.get_untracked();
                let done = stored(self.completion.with(Option::take));
                let finish = move |ok| {
                    done.with(|sender| {
                        if let Some(send) = sender.take() {
                            let _ = send.send(ok);
                        }
                    })
                };
                image(src)
                    .absolute()
                    .size_full()
                    .object_fit(nsh_core::ResizeMode::Contain)
                    .fade_duration(0_f32)
                    .opacity(move || if self.front.get() == id { 1_f32 } else { 0_f32 })
                    .on_load(move |_: &_| finish(true))
                    .on_error(move |_: &str| finish(false))
            },
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_core::{EventKind, EventPayload, MountItem};
    use nsh_engine::{EngineConfig, Root};
    use nsh_testing::Headless;
    use std::sync::{Arc, Mutex};

    #[test]
    fn future_material_keeps_the_shape_but_future_shape_uses_the_old_face() {
        let mut look = rho_mobile_core::BotLook {
            shape: "penguin".into(),
            material: "linen".into(),
            body: "#0012fe".into(),
            eyes: "#9876ef".into(),
            depth: 3,
        };
        let draw =
            |look: &rho_mobile_core::BotLook| Portrait::from_bot(BotFace::Cat, Some(look)).look;
        assert_eq!(
            draw(&look),
            Some(Look {
                shape: Shape::Penguin,
                material: Material::Flat,
                body: [0, 18, 254],
                eyes: [152, 118, 239],
                depth: 3
            })
        );
        look.shape = "future".into();
        assert_eq!(draw(&look), None);
    }

    #[component]
    fn Preview() -> impl IntoElement {
        let look = Look {
            shape: Shape::Ghost,
            material: Material::Glass,
            body: [2, 3, 4],
            eyes: [218, 200, 190],
            depth: 5,
        };
        let shown = signal(false);
        view()
            .child(working(
                move || Portrait::new(BotFace::Cat, Some(look)),
                move || shown.get(),
            ))
            .child(text("Start").on_press(move || shown.set(true)))
    }

    #[test]
    fn switching_to_still_keeps_the_loaded_frame_and_ignores_late_motion() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(Root::of::<Preview>())).unwrap();
        app.wait_for("text:Start")?;
        let seen = Arc::new(Mutex::new(Vec::new()));
        let changes = seen.clone();
        app.observe(move |_, batch| {
            let mut frames = changes.lock().unwrap();
            for item in &batch.items {
                match item {
                    MountItem::Image {
                        id,
                        source: Some(_),
                        resize_mode,
                        ..
                    } => {
                        assert_eq!(*resize_mode, nsh_core::ResizeMode::Contain);
                        frames.push((*id, false))
                    }
                    MountItem::ViewStyle { id, style } => {
                        if frames.get(1).is_some_and(|(late, _)| late == id) {
                            assert_eq!(style.opacity, 0., "late motion frame flashed");
                        }
                        if let Some((_, visible)) = frames.iter_mut().find(|(node, _)| node == id) {
                            *visible = style.opacity > 0.;
                        }
                    }
                    MountItem::Delete { id } => {
                        if let Some((_, visible)) = frames.iter_mut().find(|(node, _)| node == id) {
                            *visible = false;
                        }
                    }
                    _ => {}
                }
            }
        });
        let control = app.engine().control();
        let load = |i: usize| {
            control.dispatch_event(
                seen.lock().unwrap()[i].0,
                EventKind::Load,
                EventPayload::Image(Default::default()),
            )
        };
        let wait = |app: &mut Headless, n| {
            app.wait_until("portrait", Duration::from_secs(5), |_| {
                seen.lock().unwrap().len() >= n
            })
        };
        let visible = || {
            seen.lock()
                .unwrap()
                .iter()
                .map(|(_, v)| *v)
                .collect::<Vec<_>>()
        };
        app.press("text:Start")?;
        wait(&mut app, 1)?;
        load(0);
        wait(&mut app, 2)?;
        assert_eq!(visible(), [true, false]);
        app.set_environment("reduce motion", |e| e.reduce_motion = true)?;
        wait(&mut app, 3)?;
        load(1);
        assert!(app.settle(), "late load kept the engine busy");
        assert_eq!(visible(), [true, false, false]);
        load(2);
        wait(&mut app, 4)?;
        assert_eq!(visible(), [false, false, true, false]);
        load(3);
        app.wait_until("full still", Duration::from_secs(5), |_| {
            visible() == [false, false, false, true]
        })
    }

    /// A face painted before is there from its view's first frame, not one
    /// paint later: the header's and home's come and go with their screens.
    #[test]
    fn a_face_painted_before_shows_at_once() -> Result<(), String> {
        #[component]
        fn Faces() -> impl IntoElement {
            let cache: Cache = stored(HashMap::new());
            provide_context(cache);
            let shown = signal(true);
            view()
                .child(when(
                    move || shown.get(),
                    || still(96, || Portrait::new(BotFace::Cat, None)),
                ))
                .child(text("Toggle").on_press(move || shown.update(|v| *v = !*v)))
        }
        let mut app = Headless::start(EngineConfig::new(Root::of::<Faces>())).unwrap();
        app.wait_for("text:Toggle")?;
        let faces = |app: &Headless| {
            (app.screen().layout_nodes().iter())
                .filter(|node| node.kind == nsh_core::ViewKind::Image)
                .count()
        };
        app.wait_until("painted", Duration::from_secs(5), |s| {
            (s.layout_nodes().iter()).any(|node| node.kind == nsh_core::ViewKind::Image)
        })?;
        app.press("text:Toggle")?;
        assert_eq!(faces(&app), 0);
        let batches = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&batches);
        app.observe(move |_, batch| {
            let (mut created, mut hidden) = (false, false);
            for item in &batch.items {
                created |= matches!(item, MountItem::Create { kind, .. } if *kind == nsh_core::ViewKind::Image);
                hidden |= matches!(item, MountItem::ViewStyle { style, .. } if style.opacity == 0.);
            }
            seen.lock().unwrap().push((created, hidden));
        });
        app.press("text:Toggle")?;
        assert_eq!(batches.lock().unwrap().first(), Some(&(true, false)));
        assert_eq!(faces(&app), 1, "nothing painted it again");
        Ok(())
    }
}
