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

pub(super) struct Button {
    pub focus: FocusHandle,
    pub position: Position,
    pub status: Receipt,
    pub down: Cell<bool>,
}

type Receipt = Rc<Cell<Option<Status>>>;

/// One entry per unanswered group, independent of the lifetime of a view.
#[derive(Default)]
pub(crate) struct Receipts(Vec<Answer>);

struct Answer {
    surface: String,
    call: Option<String>,
    buttons: HashMap<Target, Receipt>,
    turn: Turn,
}

enum Turn {
    WaitingAfter(Option<TurnId>),
    Running,
    Ended,
}

impl Answer {
    /// An entire turn can arrive in one batch. Idle alone isn't enough:
    /// the session may not have started the answer's turn yet.
    fn keep(&mut self, session: &Session) -> bool {
        if !matches!(self.turn, Turn::Ended) {
            if session.state().is_busy() {
                self.turn = Turn::Running;
            } else if !matches!(&self.turn, Turn::WaitingAfter(last) if last.as_ref() == session.ended_turn())
            {
                self.turn = Turn::Ended;
            }
        }
        // A turn can end before the reply reaches us. Keep the whole
        // group locked until both have arrived, in either order.
        let sending = self
            .buttons
            .values()
            .any(|status| status.get() == Some(Status::Sending));
        if sending {
            return true;
        }
        if matches!(self.turn, Turn::Ended) {
            for status in self.buttons.values() {
                status.set(None);
            }
            return false;
        }
        self.buttons
            .values()
            .any(|status| status.get() == Some(Status::Sent))
    }
}

impl Receipts {
    pub(super) fn release(&mut self, session: &Session, mut changed: impl FnMut(&str)) {
        self.0.retain_mut(|answer| {
            let keep = answer.keep(session);
            if !keep {
                changed(&answer.surface);
            }
            keep
        });
    }

    pub(super) fn restore(&mut self, panel: &mut SurfacePanel) {
        self.0.retain(|answer| {
            if answer.surface != panel.surface {
                return true;
            }
            if answer.call != panel.call {
                return false;
            }
            for (target, status) in &answer.buttons {
                if let Some(button) = panel.buttons.get_mut(target).and_then(Rc::get_mut) {
                    button.status = Rc::clone(status);
                }
            }
            true
        });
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
    pub(crate) fn sending(
        &self,
        target: &Target,
        receipts: &mut Receipts,
        session: &Session,
        cx: &mut Context<'_, Self>,
    ) -> Pending {
        let mut buttons = HashMap::new();
        if let Some(tree) = &self.tree {
            for member in alternatives(&tree.root, target) {
                let button = &self.buttons[member];
                button.status.set(Some(if member == target {
                    Status::Sending
                } else {
                    Status::Alternative
                }));
                buttons.insert(member.clone(), Rc::clone(&button.status));
            }
        }
        cx.notify();
        let pending = Pending(buttons.values().map(Rc::clone).collect());
        let turn = if session.state().is_busy() {
            Turn::Running
        } else {
            Turn::WaitingAfter(session.ended_turn().cloned())
        };
        receipts.0.push(Answer {
            surface: self.surface.clone(),
            call: self.call.clone(),
            buttons,
            turn,
        });
        pending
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
                    position: Position::default(),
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
