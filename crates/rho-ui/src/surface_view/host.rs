//! The surfaces of the session a session view shows: its store, and the
//! panel that draws each surface.

use std::{
    collections::{HashMap, HashSet},
    rc::Rc,
};

use gpui_kit::{App, AppContext as _, Context, Entity, Subscription, Window};
use rho_ui_core::{
    surface::{Acted, Action, Pointer, SurfaceAction, SurfaceRef, SurfaceStore, Target},
    Session,
};
use serde_json::Value;

use super::{pointer::PointerIntent, Carries, Receipts, SurfacePanel};
use crate::session_view::SessionView;

/// The surfaces a session's `ui` calls showed. It goes with the session
/// view, which keeps it while the session is followed again, unless the
/// daemon replays the whole conversation: the view then starts a new one,
/// and the replay builds them again. A replay after a saved entry places
/// again the surfaces after it, which this already draws.
#[derive(Default)]
pub(crate) struct Surfaces {
    store: SurfaceStore,
    pointer: Rc<PointerIntent>,
    /// The panel of each surface, by surface ID.
    panels: HashMap<String, Drawn>,
    /// The surfaces, by ID, the user gave something the session hasn't
    /// taken.
    given: HashSet<String>,
    pending: usize,
    pub(crate) receipts: Receipts,
}

struct Drawn {
    panel: Entity<SurfacePanel>,
    _subscriptions: [Subscription; 2],
}

impl Surfaces {
    pub(crate) fn take_receipts(&mut self, cx: &App) -> Receipts {
        for drawn in self.panels.values() {
            self.receipts.remember(drawn.panel.read(cx));
        }
        std::mem::take(&mut self.receipts)
    }

    pub(crate) fn replay(&mut self, cx: &App) {
        *self = Self {
            receipts: self.take_receipts(cx),
            pending: self.pending,
            ..Self::default()
        };
    }

    pub(crate) fn watch_pointer(
        &self,
        scroller: &Entity<gpui_kit::component::message_scroller::MessageScrollerState>,
    ) -> impl gpui_kit::IntoElement + use<> {
        self.pointer.watch(scroller)
    }

    /// Marks stale the surface the daemon refused `action` on, as it
    /// `said`. Call [`Self::redraw`] after.
    pub(crate) fn mark_stale(&mut self, action: &SurfaceAction, said: String) {
        self.store.mark_stale(action, said);
    }

    /// Writes `value`, which the user gave in `surface`. Call
    /// [`Self::redraw`] after.
    pub(crate) fn fill_in(&mut self, surface: &str, binding: &Pointer, value: Value) {
        self.store.write(surface, binding, value);
        self.given.insert(surface.to_owned());
    }

    /// Runs `action` of `target`, which the user pressed in `surface`, and
    /// which `carries` what they gave or not. Call [`Self::redraw`] after,
    /// and [`Self::finished`] once what it sends came back.
    pub(crate) fn act(
        &mut self,
        surface: &str,
        target: &Target,
        action: &Action,
        carries: Carries,
    ) -> Acted {
        let acted = self.store.act(surface, target, action);
        if acted.send.is_some() {
            self.pending += 1;
            if matches!(carries, Carries::Input) {
                self.given.remove(surface);
            }
        }
        acted
    }

    pub(crate) fn finished(&mut self, session: &Session, cx: &mut App) {
        self.pending -= 1;
        self.release_answers(session, cx);
    }

    fn release_answers(&mut self, session: &Session, cx: &mut App) {
        if !session.is_replaying() && self.receipts.turn_finished(session, self.pending) {
            for drawn in self.panels.values() {
                drawn.panel.update(cx, SurfacePanel::unlock);
            }
        }
    }

    /// `action` didn't get to the session.
    pub(crate) fn unsent(&mut self, action: &SurfaceAction) {
        self.given.insert(action.surface().to_owned());
    }

    /// Whether the user gave a surface something the session hasn't taken,
    /// or that its input refuses.
    pub(crate) fn is_filled_in(&self, cx: &App) -> bool {
        self.pending != 0
            || !self.given.is_empty()
            || (self.panels.values()).any(|drawn| drawn.panel.read(cx).has_problem())
    }

    /// The panel that draws the surface of entry `shown`, if that entry
    /// draws it: a surface moves to the latest call that showed it.
    pub(crate) fn panel(&self, shown: &SurfaceRef) -> Option<&Entity<SurfacePanel>> {
        let drawn = self.panels.get(shown.surface())?;
        self.store.draws(shown).then_some(&drawn.panel)
    }

    /// Shows the store the surfaces `session` placed, but those a call it
    /// already draws placed, then redraws.
    pub(crate) fn sync(
        &mut self,
        session: &mut Session,
        window: &mut Window,
        cx: &mut Context<'_, SessionView>,
    ) {
        for placed in session.take_placed_surfaces() {
            if !self.store.draws(placed.shown()) {
                // On catch-up an item can disappear and return in the next
                // call. Forget its focus and dialog at the first boundary.
                let retained = self.panels.contains_key(placed.shown().surface());
                self.store.show(placed);
                if retained {
                    self.redraw(window, cx);
                }
            }
        }
        self.release_answers(session, cx);
        self.redraw(window, cx);
    }

    /// Gives each surface that changed its panel as the store has it,
    /// making one for a new surface. A deleted surface's panel draws
    /// nothing, and frees its pictures.
    pub(crate) fn redraw(&mut self, window: &mut Window, cx: &mut Context<'_, SessionView>) {
        for surface in self.store.take_changed() {
            if self.store.tree(&surface).is_none() {
                self.given.remove(&surface);
            }
            let drawn = self
                .panels
                .entry(surface)
                .or_insert_with_key(|surface| draw(surface, &self.pointer, window, cx));
            let store = &self.store;
            drawn.panel.update(cx, |panel, cx| {
                panel.show(store, window, cx);
                self.receipts.restore(panel);
            });
        }
    }
}

/// A panel for `surface`, whose events go to the session view.
fn draw(
    surface: &str,
    pointer: &Rc<PointerIntent>,
    window: &mut Window,
    cx: &mut Context<'_, SessionView>,
) -> Drawn {
    let panel = cx.new(|cx| SurfacePanel::new(surface.to_owned(), Rc::clone(pointer), cx));
    let changed = surface.to_owned();
    Drawn {
        _subscriptions: [
            cx.subscribe_in(&panel, window, SessionView::on_surface_event),
            // A panel that redraws may have changed height: it moved to
            // another call or went, a check's message came or went, or
            // another tab shows.
            cx.observe(&panel, move |this, _, cx| {
                this.surface_resized(&changed, cx);
            }),
        ],
        panel,
    }
}
