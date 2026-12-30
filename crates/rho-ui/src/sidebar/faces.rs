//! The face in a bot's row, which moves as its bot works: a view of its own
//! within the row, laid out on its own, so that GPUI draws it anew for each
//! move and keeps the rest of the sidebar as it was.

use std::{collections::HashMap, sync::Arc};

use gpui_kit::{
    App, AppContext as _, Context, Entity, IntoElement, Rems, Render, StyleRefinement, Styled as _,
    Task, Window,
};
use rho_ui_core::session_list::BotDoes;

use crate::bot_face::{self, Mascot};
use crate::session_list::{Item, SessionList};

/// How large a face is in a row.
const SIZE: Rems = Rems(3.);

pub(super) struct Face {
    shows: (bot_face::Portrait, BotDoes),
    mascot: Mascot,
    tick: Option<Task<()>>,
}

impl Face {
    fn new(shows: (bot_face::Portrait, BotDoes), cx: &mut App) -> Entity<Self> {
        let now = bot_face::last_tick(cx);
        cx.new(|cx| {
            cx.on_release(|this: &mut Self, cx| this.mascot.release(cx))
                .detach();
            Self {
                shows,
                mascot: Mascot::new(shows.0, shows.1, now),
                tick: None,
            }
        })
    }
}

impl Render for Face {
    fn render(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let element = self.mascot.element(SIZE, window, cx);
        self.tick = self.mascot.every(window, cx).map(|every| {
            let wait = bot_face::next_tick(every, cx);
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(wait).await;
                let _ = this.update(cx, |_, cx| cx.notify());
            })
        });
        element
    }
}

/// The faces of the bots `list` has, by their rows' element IDs.
#[derive(Default)]
pub(super) struct Faces(HashMap<Arc<str>, Entity<Face>>);

impl Faces {
    /// Has each show what its bot does by `list`.
    pub(super) fn follow(&mut self, list: &SessionList, cx: &mut App) {
        let bots: HashMap<_, _> = (list.items().iter())
            .filter_map(|&item| match item {
                Item::Session(ix) => {
                    let row = list.row_at(ix);
                    Some((
                        &row.element_id,
                        (
                            bot_face::Portrait::new(row.bot?, row.bot_look.as_ref()),
                            list.bot_does(row),
                        ),
                    ))
                }
                _ => None,
            })
            .collect();
        self.0.retain(|id, _| bots.contains_key(id));
        for (id, shows) in bots {
            let face = (self.0.entry(Arc::clone(id))).or_insert_with(|| Face::new(shows, cx));
            face.update(cx, |face, cx| {
                if face.shows != shows {
                    face.shows = shows;
                    face.mascot.set(shows.0, shows.1);
                    cx.notify();
                }
            });
        }
    }

    pub(super) fn of(&self, row: &str) -> Option<impl IntoElement> {
        let room = StyleRefinement::default().size(SIZE).flex_shrink_0();
        Some(self.0.get(row)?.clone().cached(room))
    }
}
