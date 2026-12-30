//! The pictures in one open bot editor. A colour change reuses the
//! geometry, and leaves each finished picture up until its replacement.
use std::{collections::HashMap, sync::Arc};

use futures::lock::Mutex;
use gpui_kit::{
    div, img, App, Context, Div, Entity, ParentElement as _, Rems, RenderImage, Styled as _, Task,
    Window,
};
use rho_ui_mascot::{Look, Material, Prepared, Shape};

use super::{image, side, Still};

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Place {
    Large,
    Row,
    Shape(Shape),
    Material(Material),
}

struct Picture {
    key: Still,
    pixels: Arc<RenderImage>,
    prepared: Option<Arc<Mutex<Prepared>>>,
}

impl Picture {
    async fn draw(key: Still, cached: Option<Arc<Mutex<Prepared>>>) -> Self {
        let Still(look, side) = key;
        // A superseded batch may still be drawing. Keep the surface in
        // its slot so cancelling the batch doesn't discard its geometry.
        let prepared = cached.unwrap_or_else(|| {
            Arc::new(Mutex::new(Prepared::new(
                look.shape,
                look.material,
                look.depth,
                side,
            )))
        });
        let pixels = image(prepared.lock().await.still(look.body, look.eyes));
        Self {
            key,
            pixels,
            prepared: Some(prepared),
        }
    }

    fn reuse(&mut self, Still(new, side): Still) -> Option<Arc<Mutex<Prepared>>> {
        let Still(old, old_side) = self.key;
        if old_side == side
            && old.shape == new.shape
            && old.material == new.material
            && old.depth == new.depth
        {
            self.prepared.clone()
        } else {
            // Keep only the pixels while the new geometry is prepared.
            self.prepared = None;
            None
        }
    }
}

#[derive(Default)]
struct Gallery {
    wanted: Vec<(Place, Still)>,
    shown: HashMap<Place, Picture>,
    task: Option<Task<()>>,
}

impl Gallery {
    fn request(&mut self, wanted: Vec<(Place, Still)>, picked: Look, cx: &mut Context<'_, Self>) {
        if self.wanted == wanted {
            return;
        }
        // One task owns the outstanding jobs. Dropping it cancels a stale
        // edit, including pictures waiting for a turn on the page.
        self.task = None;
        self.wanted = wanted;
        let mut draft = Vec::new();
        let mut large = Vec::new();
        let mut selection = Vec::new();
        let mut rest = Vec::new();
        for &(place, key @ Still(look, size)) in &self.wanted {
            let old = self.shown.get_mut(&place);
            if old.as_ref().is_some_and(|old| old.key == key) {
                continue;
            }
            if old.is_none() {
                if look.material == Material::Flat {
                    draft.push((place, key, None));
                    continue;
                }
                let flat = Look {
                    material: Material::Flat,
                    ..look
                };
                draft.push((place, Still(flat, size.min(56)), None));
            }
            let job = (place, key, old.and_then(|old| old.reuse(key)));
            if place == Place::Large {
                large.push(job);
            } else if look == picked {
                selection.push(job);
            } else {
                rest.push(job);
            }
        }
        let executor = cx.background_executor().clone();
        self.task = Some(cx.spawn(async move |gallery, cx| {
            #[cfg(target_arch = "wasm32")]
            let mut turn = web_time::Instant::now();
            for batch in [draft, large, selection, rest] {
                if batch.is_empty() {
                    continue;
                }
                #[cfg(not(target_arch = "wasm32"))]
                let pictures =
                    futures::future::join_all(batch.into_iter().map(|(place, key, cached)| {
                        executor.spawn(async move { (place, Picture::draw(key, cached).await) })
                    }))
                    .await;
                // The page has one thread. Dispatching a background job per
                // tile spent more time waiting on timers than drawing. Let
                // input through after each frame's worth of drawing instead.
                #[cfg(target_arch = "wasm32")]
                let pictures = {
                    let mut pictures = Vec::with_capacity(batch.len());
                    for (place, key, cached) in batch {
                        if turn.elapsed() >= std::time::Duration::from_secs(1) / 60 {
                            executor.timer(std::time::Duration::from_millis(1)).await;
                            turn = web_time::Instant::now();
                        }
                        pictures.push((place, Picture::draw(key, cached).await));
                    }
                    pictures
                };
                if gallery
                    .update(cx, |gallery, cx| {
                        for (place, picture) in pictures {
                            if let Some(old) = gallery.shown.insert(place, picture) {
                                cx.drop_image(old.pixels, None);
                            }
                        }
                        cx.notify();
                    })
                    .is_err()
                {
                    return;
                }
            }
        }));
    }
}

pub(crate) struct Previews<'a> {
    window: &'a Window,
    gallery: Entity<Gallery>,
    wanted: Vec<(Place, Still)>,
}

impl<'a> Previews<'a> {
    pub(crate) fn new(window: &'a mut Window, cx: &mut App) -> Self {
        let gallery = window.use_keyed_state("bot-previews", cx, |_, cx| {
            cx.on_release(|gallery: &mut Gallery, cx| {
                for (_, old) in gallery.shown.drain() {
                    cx.drop_image(old.pixels, None);
                }
            })
            .detach();
            Gallery::default()
        });
        Self {
            window,
            gallery,
            wanted: Vec::new(),
        }
    }

    pub(crate) fn render(self, picked: Look, cx: &mut App) {
        self.gallery
            .update(cx, |gallery, cx| gallery.request(self.wanted, picked, cx));
    }

    fn picture(&mut self, place: Place, look: Look, size: Rems, cx: &App) -> Div {
        let pixels = side(size, self.window);
        #[cfg(target_arch = "wasm32")]
        let pixels = pixels.min(match place {
            Place::Large => match look.material {
                Material::Fluffy => 160,
                Material::Metal => 240,
                _ => 320,
            },
            _ => 56,
        });
        self.wanted.push((place, Still(look, pixels)));
        let picture = self.gallery.read(cx).shown.get(&place);
        div()
            .size(size)
            .flex_shrink_0()
            .children(picture.map(|picture| img(Arc::clone(&picture.pixels)).size_full()))
    }

    pub(crate) fn large(&mut self, look: Look, size: Rems, cx: &App) -> Div {
        self.picture(Place::Large, look, size, cx)
    }
    pub(crate) fn row(&mut self, look: Look, size: Rems, cx: &App) -> Div {
        self.picture(Place::Row, look, size, cx)
    }
    pub(crate) fn shapes(
        &mut self,
        looks: impl Iterator<Item = Look>,
        size: Rems,
        cx: &App,
    ) -> Vec<Div> {
        looks
            .map(|look| self.picture(Place::Shape(look.shape), look, size, cx))
            .collect()
    }
    pub(crate) fn materials(
        &mut self,
        looks: impl Iterator<Item = Look>,
        size: Rems,
        cx: &App,
    ) -> Vec<Div> {
        looks
            .map(|look| self.picture(Place::Material(look.material), look, size, cx))
            .collect()
    }
}
