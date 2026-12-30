//! Adapt the saved colours and IDs once, before distributing faces to views.
use futures::FutureExt as _;
use std::{future::Future, sync::Arc, time::Duration};

use gpui_kit::{App, Asset, ImageSource, Rems, RenderImage, Window};
use rho_ui_core::{Bot, BotFace, BotLook, LookColor, LookDepth, LookId};
use rho_ui_mascot::{Frame, Look, Material, Moving, Rgb, Shape};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Portrait {
    Original(BotFace),
    Custom(Look),
}

impl From<BotFace> for Portrait {
    fn from(face: BotFace) -> Self {
        Self::Original(face)
    }
}

impl From<&Bot> for Portrait {
    fn from(bot: &Bot) -> Self {
        Self::new(bot.face, bot.look.as_ref())
    }
}

fn rgb(s: &str) -> Rgb {
    let [_, r, g, b] = u32::from_str_radix(&s[1..], 16)
        .expect("validated hex")
        .to_be_bytes();
    [r, g, b]
}

impl Portrait {
    pub(crate) fn new(face: BotFace, look: Option<&BotLook>) -> Self {
        let Some((look, shape)) =
            look.and_then(|look| Some((look, Shape::from_id(look.shape.as_str())?)))
        else {
            return Self::Original(face);
        };
        Self::Custom(Look {
            shape,
            body: rgb(look.body.as_str()),
            eyes: rgb(look.eyes.as_str()),
            depth: look.depth.get(),
            material: Material::from_id(look.material.as_str()).unwrap_or(Material::Flat),
        })
    }

    pub(crate) fn look(self) -> Look {
        match self {
            Self::Custom(look) => look,
            Self::Original(face) => {
                let (shape, _, color) = super::original(face);
                Look {
                    shape,
                    body: rgb(color),
                    eyes: rgb(super::eyes(face)),
                    material: Material::Flat,
                    depth: 6,
                }
            }
        }
    }
}

pub(crate) fn saved(look: Look) -> BotLook {
    let hex =
        |[r, g, b]: Rgb| LookColor::parse(&format!("#{r:02x}{g:02x}{b:02x}")).expect("RGB bytes");
    BotLook::new(
        LookId::parse(look.shape.id()).expect("bundled shape"),
        hex(look.body),
        hex(look.eyes),
        LookId::parse(look.material.id()).expect("bundled material"),
        LookDepth::new(look.depth).expect("editor depth"),
    )
}

pub(super) fn image(mut frame: Frame) -> Arc<RenderImage> {
    for pixel in frame.rgba.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    let pixels =
        image::RgbaImage::from_raw(frame.width, frame.height, frame.rgba).expect("RGBA frame");
    Arc::new(RenderImage::new([image::Frame::new(pixels)]))
}

#[derive(Clone, Copy, Eq, PartialEq, Hash)]
struct Still(Look, u32);

/// The same look can appear at the same size in many rows. Drop the GPUI
/// asset and GPU image once the last of those rows has left the window.
#[derive(Default)]
struct Places(std::collections::HashMap<Still, usize>);
impl gpui_kit::Global for Places {}

impl Still {
    fn show(self, window: &mut Window, cx: &mut App) -> Option<Arc<RenderImage>> {
        use std::hash::{DefaultHasher, Hash as _, Hasher as _};
        let mut hash = DefaultHasher::new();
        self.hash(&mut hash);
        window.use_keyed_state(("bot-portrait", hash.finish()), cx, |_, cx| {
            *cx.default_global::<Places>().0.entry(self).or_default() += 1;
            cx.on_release(move |(): &mut (), cx| {
                let places = &mut cx.default_global::<Places>().0;
                if let Some(count) = places.get_mut(&self) {
                    *count -= 1;
                    if *count == 0 {
                        places.remove(&self);
                        if let Some(image) = cx.fetch_asset::<Self>(&self) {
                            cx.drop_image(image, None);
                        }
                        cx.remove_asset::<Self>(&self);
                    }
                }
            })
            .detach();
        });
        window.use_asset::<Self>(&self, cx)
    }
}

impl Asset for Still {
    type Source = Self;
    type Output = Arc<RenderImage>;

    #[cfg_attr(
        not(target_arch = "wasm32"),
        expect(clippy::manual_async_fn, reason = "the asset cannot borrow App")
    )]
    fn load(
        Self(look, side): Self,
        #[cfg(not(target_arch = "wasm32"))] _: &mut App,
        #[cfg(target_arch = "wasm32")] cx: &mut App,
    ) -> impl Future<Output = Self::Output> + Send + 'static {
        #[cfg(target_arch = "wasm32")]
        let executor = cx.background_executor().clone();
        async move {
            #[cfg(target_arch = "wasm32")]
            let _turn = browser_turn(look.material, side, &executor).await;
            image(rho_ui_mascot::still(&look, side))
        }
    }
}

/// With no web workers the background future itself runs on the page.
/// Give input a turn between pictures without reducing their resolution.
#[cfg(target_arch = "wasm32")]
async fn browser_turn(
    material: Material,
    side: u32,
    executor: &gpui_kit::BackgroundExecutor,
) -> Option<futures::lock::MutexGuard<'static, ()>> {
    static PAGE: std::sync::LazyLock<futures::lock::Mutex<()>> =
        std::sync::LazyLock::new(|| futures::lock::Mutex::new(()));
    if !executor.is_main_thread() {
        return None;
    }
    // Flat placeholders are cheap. Let their executor tasks run before
    // the expensive finishes rather than wait behind all 22 tiles.
    if material == Material::Flat && side <= 56 {
        return None;
    }
    let turn = PAGE.lock().await;
    executor.timer(Duration::from_millis(1)).await;
    Some(turn)
}

pub(super) fn side(size: Rems, window: &Window) -> u32 {
    u32::from(
        size.to_pixels(window.rem_size())
            .scale(window.scale_factor()),
    )
    .max(1)
}

pub(super) fn source(of: Portrait, size: Rems) -> ImageSource {
    match of {
        Portrait::Original(face) => super::path(face).into(),
        Portrait::Custom(look) => ImageSource::from(move |window: &mut Window, cx: &mut App| {
            Still(look, side(size, window)).show(window, cx).map(Ok)
        }),
    }
}

mod previews;
pub(crate) use previews::Previews;

/// The next tick picks up the completed frame. A slow draw skips a tick,
/// never queues another job or asks a view that's gone to paint again.
#[derive(Default)]
pub(super) struct Working {
    of: Option<Still>,
    at: Option<Duration>,
    start: Duration,
    first: Option<Duration>,
    job: Option<gpui_kit::Task<(Moving, Arc<RenderImage>)>>,
    frame: Option<Arc<RenderImage>>,
}
impl Working {
    pub(super) fn frame(
        &mut self,
        look: Look,
        side: u32,
        time: Duration,
        window: &mut Window,
        cx: &App,
    ) -> Option<Arc<RenderImage>> {
        let side = look.material.motion_side(side);
        let key = Still(look, side);
        if self.of != Some(key) {
            self.clear(window);
            self.of = Some(key);
            self.start = time;
        }
        if self.at != Some(time) {
            let moving = match self.job.as_mut() {
                Some(job) => {
                    let Some((moving, frame)) = job.now_or_never() else {
                        return self.frame.clone();
                    };
                    self.first.get_or_insert(time);
                    if let Some(old) = self.frame.replace(frame) {
                        let _ = window.drop_image(old);
                    }
                    Some(moving)
                }
                None => None,
            };
            self.at = Some(time);
            let elapsed = time.saturating_sub(self.start);
            #[cfg(target_arch = "wasm32")]
            let executor = cx.background_executor().clone();
            self.job = Some(cx.background_executor().spawn(async move {
                #[cfg(target_arch = "wasm32")]
                let _turn = browser_turn(look.material, side, &executor).await;
                let mut moving = moving.unwrap_or_else(|| Moving::new(look, side));
                let frame = image(moving.frame(elapsed));
                (moving, frame)
            }));
        }
        self.frame.clone()
    }
    pub(super) fn opacity(&self, time: Duration) -> f32 {
        self.first.map_or(0., |first| {
            (time.saturating_sub(first).as_secs_f32() / super::FADE.as_secs_f32()).min(1.)
        })
    }
    pub(super) fn clear(&mut self, window: &mut Window) {
        if let Some(old) = std::mem::take(self).frame {
            let _ = window.drop_image(old);
        }
    }
    pub(super) fn release(&mut self, cx: &mut App) {
        if let Some(old) = std::mem::take(self).frame {
            cx.drop_image(old, None);
        }
    }
}
