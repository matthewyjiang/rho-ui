//! The faces in the bots' rows, which move as their bots work. The rows only
//! leave them room: GPUI draws all of a view anew when something in it
//! changes, so within the sidebar each move would draw the list. [`Faces`]
//! lies over it instead ([`crate::app::RhoApp`]), as the live line does over
//! the transcript, and the sidebar stays cached.

use std::{cell::RefCell, collections::HashMap, rc::Rc, sync::Arc};

use gpui_kit::{
    canvas, App, AppContext as _, AvailableSpace, Bounds, ContentMask, Context, Entity,
    IntoElement, ParentElement as _, Pixels, Rems, Render, Styled as _, Task, Window,
};
use rho_ui_core::{session_list::BotDoes, BotFace};

use crate::bot_face::{self, Mascot};

/// How large a face is in a row.
const SIZE: Rems = Rems(3.);

/// Where a row leaves room for its face, and what that is to show.
struct Place {
    bounds: Bounds<Pixels>,
    mask: ContentMask<Pixels>,
    /// As the sidebar fades on its way open or shut.
    opacity: f32,
    face: BotFace,
    does: BotDoes,
}

/// The places as the sidebar was last drawn, by their rows' element IDs.
#[derive(Clone, Default)]
pub(super) struct Places(Rc<RefCell<HashMap<Arc<str>, Place>>>);

impl Places {
    /// The sidebar is drawn anew.
    pub(super) fn clear(&self) {
        self.0.borrow_mut().clear();
    }

    /// The room for the face of the bot in row `id`.
    pub(super) fn room(
        &self,
        id: Arc<str>,
        (face, does): (BotFace, BotDoes),
        opacity: f32,
    ) -> impl IntoElement {
        let places = self.clone();
        let note = move |bounds, window: &mut Window, _: &mut App| {
            let mask = window.content_mask();
            let place = Place {
                bounds,
                mask,
                opacity,
                face,
                does,
            };
            places.0.borrow_mut().insert(id, place);
        };
        canvas(note, |_, (), _, _| {}).size(SIZE).flex_shrink_0()
    }
}

pub(crate) struct Faces {
    places: Places,
    mascots: HashMap<Arc<str>, Mascot>,
    tick: Option<Task<()>>,
}

impl Faces {
    pub(super) fn new(places: Places, cx: &mut App) -> Entity<Self> {
        cx.new(|cx| {
            cx.on_release(|this: &mut Self, cx| {
                for (_, mascot) in this.mascots.drain() {
                    mascot.release(cx);
                }
            })
            .detach();
            Self {
                places,
                mascots: HashMap::new(),
                tick: None,
            }
        })
    }

    /// The faces where the sidebar, drawn just before, left them room.
    fn lay(
        &mut self,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Vec<(gpui_kit::AnyElement, ContentMask<Pixels>)> {
        let places = Rc::clone(&self.places.0);
        let places = places.borrow();
        let gone = |id: &Arc<str>, _: &mut Mascot| !places.contains_key(id);
        for (_, mascot) in self.mascots.extract_if(gone) {
            mascot.release(cx);
        }
        let now = bot_face::last_tick(cx);
        let (mut laid, mut tick) = (Vec::new(), None);
        for (id, place) in places.iter() {
            let mascot = (self.mascots.entry(Arc::clone(id)))
                .or_insert_with(|| Mascot::new(place.face, place.does, now));
            mascot.set(place.face, place.does);
            if !place.mask.bounds.intersects(&place.bounds) {
                continue;
            }
            let face = mascot.element(SIZE, window, cx);
            tick = tick.into_iter().chain(mascot.every(window, cx)).min();
            let mut face = gpui_kit::div()
                .opacity(place.opacity)
                .child(face)
                .into_any_element();
            let room = place.bounds.size.map(AvailableSpace::Definite);
            window.with_content_mask(Some(place.mask), |window| {
                face.prepaint_as_root(place.bounds.origin, room, window, cx);
            });
            laid.push((face, place.mask));
        }
        self.tick = tick.map(|every| {
            let wait = bot_face::next_tick(every, cx);
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(wait).await;
                let _ = this.update(cx, |_, cx| cx.notify());
            })
        });
        laid
    }
}

impl Render for Faces {
    fn render(&mut self, _: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let this = cx.entity();
        canvas(
            move |_, window, cx| this.update(cx, |this, cx| this.lay(window, cx)),
            |_, laid, window, cx| {
                for (mut face, mask) in laid {
                    window.with_content_mask(Some(mask), |window| face.paint(window, cx));
                }
            },
        )
        .absolute()
        .size_0()
    }
}
