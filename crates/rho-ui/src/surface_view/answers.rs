//! An answer belongs to the buttons of one item, in one showing of a surface.

use std::{cell::Cell, collections::HashMap, rc::Rc};

use gpui_kit::{Context, FocusHandle, Window};
use rho_ui_core::surface::{Node, Target};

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
    pub status: Cell<Option<Status>>,
}

/// Keep the actual controls, not just their IDs: a late reply must never
/// lock or unlock the same names in a newer call.
pub(crate) struct Pending(Vec<Rc<Button>>);

impl Pending {
    pub(crate) fn finish(self, result: Result<(), &rho_ui_core::SurfaceActionError>) {
        for button in self.0 {
            if result.is_err() {
                button.status.set(None);
            } else if button.status.get() == Some(Status::Sending) {
                button.status.set(Some(Status::Sent));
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
                pending.push(Rc::clone(button));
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
            let previous = self.buttons.remove(&button.target);
            let control = match previous {
                Some(control) if !changed => control,
                old => Rc::new(Button {
                    focus: old.map_or_else(|| cx.focus_handle(), |button| button.focus.clone()),
                    position: Position::default(),
                    status: Cell::new(None),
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
