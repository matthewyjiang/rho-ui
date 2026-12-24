//! An answer belongs to the buttons of one item, in one showing of a surface.

use std::{cell::Cell, collections::HashMap, rc::Rc};

use gpui_kit::{Context, FocusHandle, Window};
use rho_ui_core::{
    surface::{Node, Target},
    Session, TurnId,
};

use super::{pointer::Position, SurfacePanel};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Status {
    Sending,
    Sent,
    Alternative,
}

#[derive(Clone)]
pub(super) struct Button {
    pub focus: FocusHandle,
    pub position: Position,
    pub status: Receipt,
    pub down: Cell<bool>,
}

type Receipt = Rc<Cell<Option<Status>>>;

/// Only the receipts travel with a session when its view is rebuilt.
#[derive(Default)]
pub(crate) struct Receipts {
    saved: HashMap<String, Saved>,
    turn: Turn,
}

#[derive(Default)]
enum Turn {
    #[default]
    None,
    WaitingAfter(Option<TurnId>),
    Running,
}

struct Saved {
    call: String,
    answers: HashMap<Target, Receipt>,
}

impl Receipts {
    pub(crate) fn pressed(&mut self, session: &Session) {
        self.turn = if session.state().is_busy() {
            Turn::Running
        } else {
            Turn::WaitingAfter(session.ended_turn().cloned())
        };
    }

    /// An entire turn can arrive in one batch. Idle alone isn't enough:
    /// the session may not have started the answer's turn yet.
    pub(super) fn turn_finished(&mut self, session: &Session, pending: usize) -> bool {
        if matches!(self.turn, Turn::None) {
            return false;
        }
        if session.state().is_busy() {
            self.turn = Turn::Running;
            return false;
        }
        // The end of the turn may arrive before the RPC's reply.
        if pending != 0 {
            return false;
        }
        if matches!(&self.turn, Turn::WaitingAfter(last) if last.as_ref() == session.ended_turn()) {
            return false;
        }
        *self = Self::default();
        true
    }

    pub(super) fn remember(&mut self, panel: &SurfacePanel) {
        let Some(call) = &panel.call else { return };
        let answers: HashMap<_, _> = panel
            .buttons
            .iter()
            .filter(|(_, button)| button.status.get().is_some())
            .map(|(target, button)| (target.clone(), Rc::clone(&button.status)))
            .collect();
        if !answers.is_empty() {
            self.saved.insert(
                panel.surface.clone(),
                Saved {
                    call: call.clone(),
                    answers,
                },
            );
        }
    }

    pub(super) fn restore(&mut self, panel: &mut SurfacePanel) {
        let Some(saved) = self.saved.remove(&panel.surface) else {
            return;
        };
        if panel.call.as_ref() == Some(&saved.call) {
            for (target, status) in saved.answers {
                if let Some(button) = panel.buttons.get_mut(&target).and_then(Rc::get_mut) {
                    button.status = status;
                }
            }
        }
    }
}

/// Keep the actual controls, not just their IDs: a late reply must never
/// lock or unlock the same names in a newer call.
pub(crate) struct Pending(Vec<Receipt>);

impl Pending {
    pub(crate) fn finish(self, result: Result<(), &rho_ui_core::SurfaceActionError>) {
        for status in self.0 {
            if result.is_err() {
                status.set(None);
            } else if status.get() == Some(Status::Sending) {
                status.set(Some(Status::Sent));
            }
        }
    }
}

/// Buttons that share a parent are alternatives. A root button is alone.
fn alternatives<'a>(root: &'a Node, target: &'a Target) -> Vec<&'a Target> {
    for node in root.descendants() {
        let buttons: Vec<_> = node
            .children()
            .into_iter()
            .filter_map(|child| match child {
                Node::Button(button) => Some(&button.target),
                _ => None,
            })
            .collect();
        if buttons.contains(&target) {
            return buttons;
        }
    }
    vec![target]
}

impl SurfacePanel {
    pub(super) fn unlock(&mut self, cx: &mut Context<'_, Self>) {
        let mut changed = false;
        for button in self.buttons.values_mut() {
            if button.status.get().is_some() {
                Rc::make_mut(button).status = Receipt::default();
                changed = true;
            }
        }
        if changed {
            cx.notify();
        }
    }

    pub(crate) fn sending(&self, target: &Target, cx: &mut Context<'_, Self>) -> Pending {
        let mut pending = Vec::new();
        if let Some(tree) = &self.tree {
            for member in alternatives(&tree.root, target) {
                let button = &self.buttons[member];
                button.status.set(Some(if member == target {
                    Status::Sending
                } else {
                    Status::Alternative
                }));
                pending.push(Rc::clone(&button.status));
            }
        }
        cx.notify();
        Pending(pending)
    }

    pub(super) fn sync_buttons(
        &mut self,
        call: Option<&str>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let changed = self.call.as_deref() != call;
        self.call = call.map(str::to_owned);
        let mut buttons = HashMap::new();
        for node in self.tree.iter().flat_map(|tree| tree.root.descendants()) {
            let Node::Button(button) = node else { continue };
            // A template's scope identifies a slot, not the item in it.
            let previous = if changed && button.target.item().is_some() {
                None
            } else {
                self.buttons.remove(&button.target)
            };
            let control = match previous {
                Some(control) if !changed => control,
                old => Rc::new(Button {
                    focus: old.map_or_else(|| cx.focus_handle(), |button| button.focus.clone()),
                    position: self.pointer.position(),
                    status: Receipt::default(),
                    down: Cell::new(false),
                }),
            };
            buttons.insert(button.target.clone(), control);
        }
        if self
            .buttons
            .values()
            .any(|button| button.focus.is_focused(window))
        {
            window.blur(cx);
        }
        self.buttons = buttons;
    }
}
