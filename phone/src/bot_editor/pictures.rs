//! The editor's pictures of bots, drawn one after the other off the engine's
//! thread: the big one, then the picked tile, then the rest. They go with
//! the views that show them.

use std::{cmp::Reverse, sync::Arc};

use nsh_core::{element::ImageSrc, prelude::*};
use rho_ui_mascot::{Frame, Look, Material, Prepared, Shape};
use tokio::{sync::Notify, task::spawn_blocking};

use crate::portrait::Layers;

/// Pixels a point.
const SCALE: f32 = 3.;

/// How soon a picture is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Rank {
    Tile,
    Picked,
    Big,
}

/// What a [`Prepared`] is good for.
type Geometry = (Shape, Material, u8, u32);

struct Place {
    id: u64,
    rank: Rank,
    want: Look,
    side: u32,
    /// What its view has now.
    drawn: Option<(Look, u32)>,
    /// Kept for the next color.
    prepared: Option<(Geometry, Prepared)>,
    layers: Layers,
    owner: Owner,
}

impl Place {
    fn done(&self) -> bool {
        self.drawn == Some((self.want, self.side))
    }
}

struct Job {
    id: u64,
    look: Look,
    side: u32,
    prepared: Option<(Geometry, Prepared)>,
}

impl Job {
    /// The next picture. A view without any gets a flat one first, which
    /// takes a fraction of the time.
    fn next(places: &mut [Place]) -> Option<Self> {
        let place = (places.iter_mut())
            .filter(|place| !place.done())
            .max_by_key(|place| (place.drawn.is_none(), place.rank, Reverse(place.id)))?;
        let mut look = place.want;
        if place.drawn.is_none() {
            look.material = Material::Flat;
        }
        Some(Self {
            id: place.id,
            look,
            side: place.side,
            prepared: place.prepared.take(),
        })
    }

    fn draw(mut self) -> (Self, Frame) {
        let Look {
            shape,
            material,
            depth,
            ..
        } = self.look;
        let geometry = (shape, material, depth, self.side);
        let (kept, mut prepared) = (self.prepared.take())
            .filter(|(kept, _)| *kept == geometry)
            .unwrap_or_else(|| {
                let prepared = Prepared::new(shape, material, depth, self.side);
                (geometry, prepared)
            });
        let frame = prepared.still(self.look.body, self.look.eyes);
        self.prepared = Some((kept, prepared));
        (self, frame)
    }
}

#[derive(Clone, Copy)]
pub(super) struct Pictures {
    places: Stored<Vec<Place>>,
    made: Stored<u64>,
    wake: Stored<Arc<Notify>>,
}

impl Pictures {
    pub(super) fn new() -> Self {
        let pictures = Self {
            places: stored(Vec::new()),
            made: stored(0),
            wake: stored(Arc::default()),
        };
        spawn(pictures.draw());
        pictures
    }

    async fn draw(self) {
        let wake = self.wake.get();
        loop {
            let Some(job) = self.places.with(|places| Job::next(places)) else {
                wake.notified().await;
                continue;
            };
            let Ok((job, frame)) = spawn_blocking(move || job.draw()).await else {
                log::error!("A bot picture failed to draw");
                return;
            };
            let shown = self.places.with(|places| {
                // It may be gone by now.
                let place = places.iter_mut().find(|place| place.id == job.id)?;
                place.drawn = Some((job.look, job.side));
                place.prepared = job.prepared;
                Some((place.owner, place.layers))
            });
            if let Some((owner, layers)) = shown {
                let src = ImageSrc::rgba(frame.width, frame.height, frame.rgba);
                owner.run(|| spawn(layers.show(src)));
            }
        }
    }

    /// The bot of `look` in a square of `size`. It shows its last picture
    /// until the next one is there.
    pub(super) fn view(
        self,
        size: impl Fn() -> Points + Copy + 'static,
        rank: impl Fn() -> Rank + 'static,
        look: impl Fn() -> Look + 'static,
    ) -> View {
        let layers = Layers::empty();
        let id = self.made.with(|made| {
            *made += 1;
            *made
        });
        let owner = Owner::current();
        effect(move || {
            let (rank, want) = (rank(), look());
            let side = (size().0 * SCALE).round() as u32;
            self.places.with(|places| {
                if let Some(place) = places.iter_mut().find(|place| place.id == id) {
                    (place.rank, place.want, place.side) = (rank, want, side);
                } else {
                    places.push(Place {
                        id,
                        rank,
                        want,
                        side,
                        drawn: None,
                        prepared: None,
                        layers,
                        owner,
                    });
                }
            });
            self.wake.with(|wake| wake.notify_one());
        });
        cleanup(move || {
            // Goes with the page too, in either order.
            self.places
                .try_with(|places| places.retain(|place| place.id != id));
        });
        view()
            .size(size)
            .pointer_events(PointerEvents::None)
            .accessibility_elements_hidden(true)
            .child(layers.view())
    }
}
