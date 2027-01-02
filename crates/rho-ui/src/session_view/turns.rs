//! Going to a turn of the session, from the transcript's rail
//! ([`crate::transcript::turn_rail`]) or the commands for the turn before and
//! after, and the session's tree as the rail shows it.

use std::rc::Rc;

use gpui_kit::{AnyElement, Context, SharedString, Task, Window};
use rho_ui_core::{Capability, Location, SessionTree};

use super::{subagent::Writer, Loading, SessionView};
use crate::transcript::{Beside, Goal, RailSource};

/// The session's tree for the rail alone: the newest one read, which stays
/// until a newer one is there. It is the one the messages' moves come from
/// ([`super::history`]) or one asked for here, as a turn runs or while the
/// view only observes the session. Before 3.32, rho refuses during a turn and
/// for a session it hasn't loaded.
#[derive(Default)]
pub(super) struct RailTree {
    shown: Option<Rc<SessionTree>>,
    ask: Ask,
}

/// Whether the rail's own read of the tree is due.
#[derive(Default)]
enum Ask {
    /// Once the session has caught up.
    #[default]
    Wanted,
    /// Dropped, which cancels it, once its answer would be stale.
    Reading { _read: Task<()> },
    /// It was answered or refused.
    Done,
}

impl RailTree {
    /// The view follows the session anew, or a turn it only watches ended.
    pub(super) fn ask_again(&mut self) {
        self.ask = Ask::Wanted;
    }

    /// `tree` was read just now.
    pub(super) fn read(&mut self, tree: Rc<SessionTree>) {
        self.shown = Some(tree);
        self.ask = Ask::Done;
    }
}

impl SessionView {
    /// Reads the tree for the rail alone, if that is due and nothing else
    /// reads it: at rest, a view that holds the session reads it for the
    /// messages' moves ([`Self::read_history`]).
    pub(super) fn read_rail_tree(&mut self, cx: &mut Context<'_, Self>) {
        let engine = self.session.engine();
        if engine.unavailable(Capability::Rewind).is_some() {
            // One read before a handoff would never be replaced, and lacks
            // the turns since.
            self.rail = RailTree::default();
            return;
        }
        let alone = match self.writer {
            Writer::Observer => true,
            Writer::User => self.is_busy(),
            Writer::Run | Writer::Observing { .. } | Writer::Joining { .. } => false,
        };
        let caught_up = matches!(self.loading, Loading::Ready) && !self.session.is_replaying();
        if !alone || !caught_up || !matches!(self.rail.ask, Ask::Wanted) || !self.has_tree() {
            return;
        }
        let (daemon, id) = (self.daemon.clone(), self.session.id().clone());
        let read = cx.spawn(async move |this, cx| {
            let tree = daemon.session_tree(&id).await;
            let _ = this.update(cx, |this, cx| {
                match tree {
                    Ok(tree) => this.rail.read(Rc::new(tree)),
                    Err(_) => this.rail.ask = Ask::Done,
                }
                cx.notify();
            });
        });
        self.rail.ask = Ask::Reading { _read: read };
    }

    /// The rail of the session's turns, over the transcript; none in a bot's
    /// chats, which run too long for one.
    pub(super) fn render_turn_rail(
        &self,
        window: &Window,
        cx: &mut Context<'_, Self>,
    ) -> Option<AnyElement> {
        if self.bot_session().is_some() {
            return None;
        }
        let view = cx.entity().downgrade();
        let left = view.clone();
        let source = RailSource {
            tree: self.rail.shown.as_ref(),
            entries: self.loading.drawn(&self.session).unwrap_or_default(),
            older: self.session.earlier().is_some(),
            view: cx.entity_id(),
            go: Rc::new(move |id, window, cx| {
                let _ = view.update(cx, |this, cx| this.go_to_turn(id, window, cx));
            }),
            leave: Rc::new(move |window, cx| {
                let _ = left.update(cx, |this, cx| {
                    if this.transcript.seeks() {
                        this.transcript.call_off_jump();
                    }
                    window.focus(&this.focus_target(window, cx), cx);
                });
            }),
        };
        self.transcript.render_turn_rail(source, window, cx)
    }

    /// Goes to the turn of prompt `id`, once its page of older history is in.
    pub(super) fn go_to_turn(
        &mut self,
        id: SharedString,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let entries = self.loading.drawn(&self.session).unwrap_or_default();
        self.transcript
            .go_to(Goal::Turn(id), entries, &self.surfaces, cx);
        self.seek_turn(window, cx);
        cx.notify();
    }

    /// Goes to the message at `at`, once its page of older history is in.
    pub(crate) fn show_message(
        &mut self,
        at: Location,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let entries = self.loading.drawn(&self.session).unwrap_or_default();
        self.transcript
            .go_to(Goal::Message(at), entries, &self.surfaces, cx);
        self.seek_turn(window, cx);
        cx.notify();
    }

    /// Whether pages are to come in before it goes where it was asked to.
    pub(crate) fn is_on_its_way(&self) -> bool {
        self.transcript.seeks()
    }

    /// Stays where it is instead.
    pub(crate) fn stay(&self, cx: &mut Context<'_, Self>) {
        self.transcript.call_off_jump();
        cx.notify();
    }

    /// Goes to the turn `beside` the one on screen. Before the first one
    /// known, that is the top of what is loaded, which loads more.
    pub(crate) fn step_turn(
        &mut self,
        beside: Beside,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.close_messages(window, cx);
        let entries = self.loading.drawn(&self.session).unwrap_or_default();
        let turn = self
            .transcript
            .turn_beside(beside, self.rail.shown.as_ref(), entries, window);
        if let Some(turn) = turn {
            self.go_to_turn(turn, window, cx);
        } else if beside == Beside::Previous
            && self.session.earlier().is_some()
            && !self.transcript.seeks()
        {
            self.transcript.scroll_to_top(cx);
            cx.notify();
        }
    }
}
