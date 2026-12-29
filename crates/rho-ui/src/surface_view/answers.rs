//! An answer belongs to the buttons of one item, in one showing of a surface,
//! or to the controls beside its title that a button elsewhere sent.

use std::{cell::Cell, collections::HashMap, rc::Rc};

use gpui_kit::{App, Context, Window};
use rho_ui_core::{
    surface::{
        answers::{alternatives, carried, control, same_section, AnswerTurn},
        Input, Pointer, SurfaceTree, Target,
    },
    Session,
};

use super::{collapsible::sections, pointer::Press, Handle, SurfacePanel};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Status {
    Sending,
    Sent,
    Alternative,
}

/// A button or an input: what can answer.
pub(super) struct Control {
    pub status: Receipt,
    /// A button's or a check box's one, or one for each option of a picker.
    pub presses: Vec<Rc<Press>>,
}

impl Control {
    pub(super) fn is_sent(&self) -> bool {
        matches!(self.status.get(), Some(Status::Sending | Status::Sent))
    }

    /// Whether it can still be pressed as `target` of `panel`. A second
    /// event can arrive before the locked control paints.
    pub(super) fn is_open(self: &Rc<Self>, panel: &Handle, target: &Target, cx: &App) -> bool {
        self.status.get().is_none()
            && panel.upgrade().is_some_and(|panel| {
                (panel.read(cx).controls.get(target))
                    .is_some_and(|current| Rc::ptr_eq(current, self))
            })
    }
}

type Receipt = Rc<Cell<Option<Status>>>;

/// One entry per unanswered group, independent of the lifetime of a view.
#[derive(Default)]
pub(crate) struct Receipts(Vec<Answer>);

struct Answer {
    surface: String,
    call: Option<String>,
    section: Option<Target>,
    controls: HashMap<Target, Receipt>,
    /// Where the inputs among them keep their values.
    places: Vec<Pointer>,
    turn: AnswerTurn,
}

impl Answer {
    fn keep(&mut self, session: &Session) -> bool {
        let ended = self.turn.ended(session);
        // A turn can end before the reply reaches us. Keep the whole
        // group locked until both have arrived, in either order.
        let sending = self
            .controls
            .values()
            .any(|status| status.get() == Some(Status::Sending));
        if sending {
            return true;
        }
        if ended {
            for status in self.controls.values() {
                status.set(None);
            }
            return false;
        }
        self.controls
            .values()
            .any(|status| status.get() == Some(Status::Sent))
    }
}

impl Receipts {
    /// Whether an input at `place` of `surface` is locked, as sent.
    pub(super) fn hold(&self, surface: &str, place: &Pointer) -> bool {
        (self.0.iter()).any(|answer| answer.surface == surface && answer.places.contains(place))
    }

    pub(super) fn release(&mut self, session: &Session, mut changed: impl FnMut(&str)) {
        self.0.retain_mut(|answer| {
            let keep = answer.keep(session);
            if !keep {
                changed(&answer.surface);
            }
            keep
        });
    }

    pub(super) fn restore(&mut self, panel: &mut SurfacePanel, previous: Option<&SurfaceTree>) {
        self.0.retain_mut(|answer| {
            if answer.surface != panel.surface {
                return true;
            }
            if answer.call != panel.call {
                // Compare across this call, not with the time of the press:
                // an edit the reader made meanwhile is not an answer.
                let same = answer.section.as_ref().is_some_and(|id| {
                    let of = |tree| sections(tree).find(|section| section.target == *id);
                    of(previous)
                        .zip(of(panel.tree.as_ref()))
                        .is_some_and(|(before, after)| same_section(before, after))
                });
                if !same {
                    return false;
                }
                answer.call.clone_from(&panel.call);
            }
            for (target, status) in &answer.controls {
                if let Some(control) = panel.controls.get_mut(target).and_then(Rc::get_mut) {
                    control.status = Rc::clone(status);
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

impl SurfacePanel {
    /// Locks what the pressed button `target` answers: its alternatives, and
    /// the choices beside other titles that it sends.
    pub(crate) fn sending(
        &self,
        target: &Target,
        receipts: &mut Receipts,
        session: &Session,
        cx: &mut Context<'_, Self>,
    ) -> Pending {
        let turn = AnswerTurn::new(session);
        let mut sent = Vec::new();
        if let Some(tree) = &self.tree {
            let (section, buttons) = alternatives(&tree.root, target);
            let buttons = buttons.into_iter().map(|button| {
                if button == target {
                    (button, Status::Sending)
                } else {
                    (button, Status::Alternative)
                }
            });
            let section = section.map(|section| &section.target);
            sent.push((section, self.lock(buttons), Vec::new()));
            for (section, inputs) in carried(tree, target) {
                let inputs: Vec<_> = inputs.collect();
                let targets = inputs.iter().map(|input| &input.target);
                let locked = self.lock(targets.map(|target| (target, Status::Sending)));
                if !locked.is_empty() {
                    let places = (inputs.into_iter())
                        .filter(|input| locked.contains_key(&input.target))
                        .filter_map(|input| input.binding.clone());
                    let places = places.collect();
                    sent.push((Some(section), locked, places));
                }
            }
        }
        cx.notify();
        let pending = sent.iter().flat_map(|(_, controls, _)| controls.values());
        let pending = Pending(pending.map(Rc::clone).collect());
        receipts
            .0
            .extend(sent.into_iter().map(|(section, controls, places)| Answer {
                surface: self.surface.clone(),
                call: self.call.clone(),
                section: section.cloned(),
                controls,
                places,
                turn: turn.clone(),
            }));
        pending
    }

    /// Gives each of `controls` its status, but one an earlier answer locked:
    /// that one opens with the earlier answer.
    fn lock<'a>(
        &self,
        controls: impl Iterator<Item = (&'a Target, Status)>,
    ) -> HashMap<Target, Receipt> {
        controls
            .filter_map(|(target, status)| {
                let receipt = &self.controls[target].status;
                receipt.get().is_none().then(|| {
                    receipt.set(Some(status));
                    (target.clone(), Rc::clone(receipt))
                })
            })
            .collect()
    }

    /// Whether the user sent an answer with one of `controls`, which the turn
    /// that took it hasn't ended yet.
    pub(super) fn is_sent(&self, controls: &[Target]) -> bool {
        let mut controls = controls
            .iter()
            .filter_map(|target| self.controls.get(target));
        controls.any(|control| control.is_sent())
    }

    /// Whether `input` takes nothing now: nothing would keep it, the surface
    /// is out of date, or it is sent.
    pub(super) fn is_closed(&self, input: &Input) -> bool {
        input.binding.is_none()
            || self.stale.is_some()
            || (self.controls.get(&input.target))
                .is_some_and(|control| control.status.get().is_some())
    }

    pub(super) fn sync_controls(
        &mut self,
        call: Option<&str>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let changed = self.call.as_deref() != call;
        self.call = call.map(str::to_owned);
        let (mut controls, mut loses_focus) = (HashMap::new(), false);
        for node in self.tree.iter().flat_map(|tree| tree.root.descendants()) {
            let Some((target, presses)) = control(node) else {
                continue;
            };
            // One control can be in several places, such as in two tabs.
            if controls.contains_key(target) {
                continue;
            }
            // A template's scope identifies a slot, not the item in it.
            let previous = if changed && target.item().is_some() {
                None
            } else {
                self.controls.remove(target)
            };
            let control = match previous {
                Some(control) if !changed && control.presses.len() == presses => control,
                old => {
                    let mut old = old.iter().flat_map(|old| &old.presses);
                    let focus = std::iter::repeat_with(|| {
                        old.next()
                            .map_or_else(|| cx.focus_handle(), |press| press.focus.clone())
                    });
                    let presses = focus.map(Press::new).map(Rc::new).take(presses).collect();
                    // A picker can have fewer options than before.
                    loses_focus |= old.any(|press| press.focus.is_focused(window));
                    Rc::new(Control {
                        status: Receipt::default(),
                        presses,
                    })
                }
            };
            controls.insert(target.clone(), control);
        }
        let mut gone = self.controls.values().flat_map(|old| &old.presses);
        if loses_focus || gone.any(|press| press.focus.is_focused(window)) {
            window.blur(cx);
        }
        self.controls = controls;
    }
}
