//! The surfaces of the session a session view shows: its store, and the
//! panel that draws each surface.

use std::{
    collections::{HashMap, HashSet},
    rc::Rc,
};

use gpui_kit::{App, AppContext as _, Context, Entity, Subscription, Window};
use rho_ui_core::{
    surface::{Acted, Action, Pointer, SurfaceAction, SurfaceRef, SurfaceStore, Target},
    Session, TurnId,
};
use serde_json::Value;

use super::{collapsible::SectionsLeft, pointer::PointerIntent, Carries, Receipts, SurfacePanel};
use crate::{
    machines::Place, pictures::Pictures, session_view::SessionView, workspaces::Workspaces,
};

/// The surfaces a session's `ui` calls showed. It goes with the session
/// view, which keeps it while the session is followed again, unless the
/// daemon replays the whole conversation: the view then starts a new store,
/// keeping its panels until the replay catches up. A replay after a saved
/// entry places again the surfaces after it, which this already draws.
pub(crate) struct Surfaces {
    /// The session's folder, and what reads the surfaces' pictures there.
    folder: Place,
    workspaces: Entity<Workspaces>,
    store: SurfaceStore,
    replaying: bool,
    pointer: Rc<PointerIntent>,
    /// The panel of each surface, by surface ID.
    panels: HashMap<String, Drawn>,
    /// The surfaces, by ID, the user gave something the session hasn't
    /// taken.
    given: HashSet<String>,
    pending: usize,
    pub(crate) receipts: Receipts,
    /// The sections the reader left open or shut in the view before this
    /// one, of surfaces without a panel yet.
    sections: HashMap<String, SectionsLeft>,
    /// The turn that had ended last when the pictures that couldn't be
    /// read were last tried.
    ended_turn: Option<TurnId>,
}

/// What a session view that goes leaves for the next one.
pub(crate) struct Left {
    receipts: Receipts,
    sections: HashMap<String, SectionsLeft>,
}

struct Drawn {
    panel: Entity<SurfacePanel>,
    _subscriptions: [Subscription; 2],
}

impl Surfaces {
    /// No surfaces yet, of a session in `folder`.
    pub(crate) fn new(folder: Place, workspaces: Entity<Workspaces>) -> Self {
        Self {
            folder,
            workspaces,
            store: SurfaceStore::default(),
            replaying: false,
            pointer: Rc::default(),
            panels: HashMap::new(),
            given: HashSet::new(),
            pending: 0,
            receipts: Receipts::default(),
            sections: HashMap::new(),
            ended_turn: None,
        }
    }

    /// The session places surfaces again, after those the store keeps. A
    /// panel changes only once they are all there, so that what a call took
    /// away and a later one brought back stays as the reader left it.
    pub(crate) fn replay(&mut self) {
        self.replaying = true;
    }

    /// [`Self::replay`] of the whole conversation, for a new store.
    pub(crate) fn replay_all(&mut self) {
        self.store = SurfaceStore::default();
        self.given.clear();
        self.replay();
    }

    /// What the reader did in the surfaces, as the view goes.
    pub(crate) fn leave(&mut self, cx: &App) -> Left {
        let mut sections = std::mem::take(&mut self.sections);
        let drawn = self.panels.iter();
        sections.extend(
            drawn.map(|(surface, drawn)| (surface.clone(), drawn.panel.read(cx).sections_left())),
        );
        Left {
            receipts: std::mem::take(&mut self.receipts),
            sections,
        }
    }

    /// Goes on from what the view before this one left.
    pub(crate) fn take_up(&mut self, left: Left) {
        self.receipts = left.receipts;
        self.sections = left.sections;
    }

    pub(crate) fn watch_pointer(&self) -> impl gpui_kit::IntoElement + use<> {
        self.pointer.watch()
    }

    /// The user scrolled the transcript, which the next frame draws.
    pub(crate) fn scrolled(&self, window: &gpui_kit::Window) {
        self.pointer.scrolled(window);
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
        if !session.is_replaying() {
            self.receipts.release(session, |surface| {
                if let Some(drawn) = self.panels.get(surface) {
                    drawn.panel.update(cx, |_, cx| cx.notify());
                }
            });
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
                if retained && !self.replaying {
                    self.redraw(window, cx);
                }
            }
        }
        // What a page of older history will place again isn't gone.
        if std::mem::take(&mut self.replaying) && session.earlier().is_none() {
            self.panels
                .retain(|surface, _| self.store.drawn_under(surface).is_some());
        }
        self.release_answers(session, cx);
        self.redraw(window, cx);
        if self.ended_turn.as_ref() != session.ended_turn() {
            self.ended_turn = session.ended_turn().cloned();
            // The turn may have written files that weren't there.
            for drawn in self.panels.values() {
                let files = drawn.panel.read(cx).files.clone();
                files.update(cx, Pictures::retry);
            }
        }
    }

    /// Gives each surface that changed its panel as the store has it,
    /// making one for a new surface. A deleted surface's panel draws
    /// nothing, and frees its pictures.
    pub(crate) fn redraw(&mut self, window: &mut Window, cx: &mut Context<'_, SessionView>) {
        for surface in self.store.take_changed() {
            if self.store.tree(&surface).is_none() {
                self.given.remove(&surface);
            }
            let drawn = self.panels.entry(surface).or_insert_with_key(|surface| {
                let left = self.sections.remove(surface).unwrap_or_default();
                let (folder, workspaces) = (self.folder.clone(), self.workspaces.clone());
                let files = cx.new(|_| Pictures::files(folder, workspaces));
                draw(surface, &self.pointer, left, files, window, cx)
            });
            let store = &self.store;
            let receipts = &mut self.receipts;
            drawn.panel.update(cx, |panel, cx| {
                let previous = panel.show(store, window, cx);
                receipts.restore(panel, previous.as_ref());
            });
        }
    }
}

/// A panel for `surface`, whose events go to the session view. `files` reads
/// its pictures.
fn draw(
    surface: &str,
    pointer: &Rc<PointerIntent>,
    left: SectionsLeft,
    files: Entity<Pictures>,
    window: &mut Window,
    cx: &mut Context<'_, SessionView>,
) -> Drawn {
    let panel =
        cx.new(|cx| SurfacePanel::new(surface.to_owned(), Rc::clone(pointer), left, files, cx));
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
