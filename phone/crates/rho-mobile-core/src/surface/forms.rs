//! A call can wait for one action, or mark separate sections as waiting.
//! An accepted event is a receipt for what it carried, not a completed call.

use std::{collections::HashMap, fmt};

use rho_ui_core::{
    surface::{
        answers::{carried, same_section, AnswerTurn, Marked},
        Collapsible, Entered, Node, PlacedSurface, SurfaceTree, Target,
    },
    Entry, Session, ToolContent, ToolStatus,
};
use serde_json::Value;

use super::{Draft, SurfacePart, SurfaceState, SurfaceTarget, Surfaces};

#[derive(Default)]
pub(crate) struct Drafts {
    entered: Vec<Entered>,
    numbers: HashMap<(String, SurfaceTarget), Draft>,
}

impl Drafts {
    pub(crate) fn is_empty(&self) -> bool {
        self.entered.is_empty() && self.numbers.is_empty()
    }
}

impl fmt::Debug for Drafts {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Drafts").finish_non_exhaustive()
    }
}

#[derive(Default)]
pub(super) struct Form {
    call: Option<SurfaceState>,
    pub(super) answers: HashMap<Target, (Vec<Target>, AnswerTurn)>,
}

impl SurfaceState {
    pub(super) fn finished(self) -> bool {
        matches!(self, Self::Answered | Self::Closed)
    }
}

pub(super) fn answered(tree: &SurfaceTree, target: &Target) -> Vec<Marked> {
    let mut controls = vec![target];
    for (_, inputs) in carried(tree, target) {
        controls.extend(inputs.map(|input| &input.target));
    }
    tree.marked()
        .into_iter()
        .filter(|part| controls.iter().any(|target| part.controls.contains(target)))
        .collect()
}

fn section<'a>(tree: Option<&'a SurfaceTree>, target: &Target) -> Option<&'a Collapsible> {
    tree?.root.descendants().find_map(|node| match node {
        Node::Collapsible(part) if &part.target == target => Some(part),
        _ => None,
    })
}

impl Surfaces {
    pub(super) fn show(&mut self, placed: PlacedSurface) {
        let id = placed.shown().surface().to_owned();
        self.clear_obscured(&id);
        let form = self.forms.entry(id.clone()).or_default();
        form.call = None;
        if form.answers.is_empty() {
            self.store.show(placed);
            return;
        }
        let before = self.store.tree(&id);
        self.store.show(placed);
        let after = self.store.tree(&id);
        form.answers.retain(|part, _| {
            section(before.as_ref(), part)
                .zip(section(after.as_ref(), part))
                .is_some_and(|(a, b)| same_section(a, b))
        });
    }

    pub(super) fn locked(&self, id: &str, target: &Target) -> bool {
        self.forms.get(id).is_some_and(|form| {
            form.answers
                .values()
                .any(|(controls, _)| controls.contains(target))
        })
    }

    pub(crate) fn drafts(&self) -> Drafts {
        Drafts {
            entered: self
                .store
                .entered()
                .filter(|entry| !entry.is_taken())
                .cloned()
                .collect(),
            numbers: self.drafts.clone(),
        }
    }

    pub(crate) fn restore(&mut self, drafts: Drafts) {
        self.store.put_back(drafts.entered);
        self.drafts = drafts.numbers;
    }

    pub(super) fn finish(&mut self, id: &str) {
        self.obscured.remove(id);
        self.store.discard_edits(id);
        self.drafts.retain(|(surface, _), _| surface != id);
    }

    pub(super) fn update_forms(&mut self, session: &Session) {
        if self.forms.is_empty() {
            return;
        }
        let mut finished = Vec::new();
        for (id, form) in &mut self.forms {
            let Some(call) = self.store.drawn_under(id) else {
                finished.push(id.clone());
                continue;
            };
            if self.store.stale(id).is_some() || !self.store.refused(id).is_empty() {
                if form.call != Some(SurfaceState::Closed) {
                    form.call = Some(SurfaceState::Closed);
                    finished.push(id.clone());
                }
                continue;
            }
            let old = form.answers.len();
            form.answers.retain(|_, (_, turn)| !turn.ended(session));
            if form.answers.len() != old {
                self.changed.insert(id.clone());
            }
            if form
                .call
                .is_some_and(|state| state != SurfaceState::Waiting)
            {
                continue;
            }
            let Some(tool) = session
                .entries()
                .iter()
                .rev()
                .find_map(|entry| match entry {
                    Entry::Tool(tool) if tool.id() == call => Some(tool),
                    _ => None,
                })
            else {
                continue;
            };
            let state = match tool.status() {
                ToolStatus::Pending | ToolStatus::Running if session.state().is_busy() => {
                    SurfaceState::Waiting
                }
                ToolStatus::Done => {
                    // A waiting ui call returns the action itself. An ordinary
                    // display call returns a surface id and waiting count.
                    if tool.content().iter().any(|item| {
                        let ToolContent::Text(text) = item else {
                            return false;
                        };
                        serde_json::from_str::<Value>(text).is_ok_and(|v| {
                            v["sourceComponentId"].is_string() && v["name"].is_string()
                        })
                    }) {
                        SurfaceState::Answered
                    } else {
                        SurfaceState::Available
                    }
                }
                _ => SurfaceState::Closed,
            };
            if form.call != Some(state) {
                form.call = Some(state);
                self.changed.insert(id.clone());
                if state.finished() {
                    finished.push(id.clone());
                }
            }
        }
        for id in finished {
            self.finish(&id);
            if self.store.drawn_under(&id).is_none() {
                self.forms.remove(&id);
            }
        }
    }

    pub(super) fn state(&self, id: &str) -> SurfaceState {
        if self.store.stale(id).is_some() {
            return SurfaceState::Closed;
        }
        self.forms
            .get(id)
            .and_then(|form| form.call)
            .unwrap_or(SurfaceState::Closed)
    }

    pub(super) fn parts(&self, id: &str, tree: Option<&SurfaceTree>) -> Vec<SurfacePart> {
        let Some(form) = self.forms.get(id) else {
            return Vec::new();
        };
        let Some(tree) = tree else {
            return Vec::new();
        };
        tree.marked()
            .into_iter()
            .map(|part| SurfacePart {
                target: SurfaceTarget::of(&part.section),
                state: if self.state(id).finished() {
                    self.state(id)
                } else if form.answers.contains_key(&part.section) {
                    SurfaceState::Answered
                } else {
                    SurfaceState::Waiting
                },
            })
            .collect()
    }
}
