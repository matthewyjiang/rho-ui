//! Bot portraits. Only the fixed Working line asks for motion.
mod power;

use nsh_core::{element::ImageSrc, prelude::*};
use rho_mobile_core::{BotFace, MascotAnimator, MascotFrame, bot_face_still};
use rho_ui_mascot::{Look, Material, Moving, Shape};
use std::{
    cell::RefCell,
    collections::HashMap,
    time::{Duration, Instant},
};
use tokio::{sync::oneshot, task::spawn_blocking};

const SIDE: u32 = 96;
const TICK: Duration = Duration::from_millis(40);

#[derive(Clone, Copy, PartialEq, Default)]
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

    pub(crate) fn still(self, side: u32) -> impl IntoElement {
        if self.look.is_none() {
            return image(source(bot_face_still(self.face, side)))
                .size_full()
                .into_element();
        }
        let layers = Layers::new();
        spawn(self.rest(layers, side));
        layers.view().into_element()
    }

    async fn rest(self, layers: Layers, side: u32) {
        let Some(look) = self.look else {
            let face = self.face;
            if let Ok(frame) =
                spawn_blocking(move || MascotAnimator::new().frame(face, 0., false, side, true))
                    .await
            {
                layers.show(source(frame)).await;
            }
            return;
        };
        if let Some(src) = cached(look, side) {
            layers.show(src).await;
            return;
        }
        if look.material != Material::Flat {
            let flat = Look {
                material: Material::Flat,
                ..look
            };
            if let Some(src) = render(flat, side).await {
                layers.show(src).await;
            }
        }
        if let Some(src) = render(look, side).await {
            STILLS.with_borrow_mut(|images| images.insert((look.shape, side), (look, src.clone())));
            layers.show(src).await;
        }
    }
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

// Keep just the last colours and finish for each bundled shape at each icon size.
thread_local! {
    static STILLS: RefCell<HashMap<(Shape, u32), (Look, ImageSrc)>> = RefCell::default();
}

fn cached(look: Look, side: u32) -> Option<ImageSrc> {
    STILLS.with_borrow(|images| {
        let (saved, src) = images.get(&(look.shape, side))?;
        (*saved == look).then(|| src.clone())
    })
}

async fn render(look: Look, side: u32) -> Option<ImageSrc> {
    let frame = spawn_blocking(move || rho_ui_mascot::still(&look, side))
        .await
        .ok()?;
    Some(ImageSrc::rgba(frame.width, frame.height, frame.rgba))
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
    let layers = Layers::new();
    effect(move || {
        let portrait = portrait();
        if !shown() {
            return;
        }
        let still = reduce_motion() || saver.get();
        let task = spawn(async move {
            if still {
                portrait.rest(layers, SIDE).await;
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
    let Ok(mut draw) = spawn_blocking(move || painter(portrait)).await else {
        return;
    };
    loop {
        let next = Instant::now() + TICK;
        let Ok((renderer, frame)) = spawn_blocking(move || {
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
struct Layers {
    front: Signal<u64>,
    frames: Signal<Vec<(u64, ImageSrc)>>,
    completion: Stored<Option<oneshot::Sender<bool>>>,
}

impl Layers {
    fn new() -> Self {
        Self {
            front: signal(0),
            frames: signal(Vec::new()),
            completion: stored(None),
        }
    }

    async fn show(self, src: ImageSrc) {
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

    fn view(self) -> impl IntoElement {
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
}
