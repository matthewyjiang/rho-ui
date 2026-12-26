//! The parts of a surface that wait for the user: each section the agent
//! marked with `waits`, wherever it is, also in one that is shut, in a tab
//! that doesn't show, or in a row that a long list leaves out. rho counts the same ones (its `tools/ui/waiting.rs`),
//! but for those a button outside them answered, which it counts until the
//! turn ends.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
};

use gpui_kit::{App, Bounds, Context, FocusHandle, Pixels, SharedString, Window};
use rho_ui_core::surface::{Node, Stack, SurfaceTree, Target};

use super::{answers::control, element_id, Part, SurfacePanel};

/// What waits: a section of a surface, or all of a surface whose call waits
/// for an answer on it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PartId {
    surface: String,
    pub(super) section: Option<Target>,
}

impl PartId {
    pub(crate) fn surface(&self) -> &str {
        &self.surface
    }
}

/// Where a part was drawn.
#[derive(Clone, Copy, Debug)]
pub(crate) struct PartPlace {
    pub(crate) bounds: Bounds<Pixels>,
    /// How far below its surface's top that is.
    pub(crate) down: Pixels,
}

/// A marked section, with the controls that can answer it: those in no
/// marked section inside it.
struct Marked {
    section: Target,
    controls: Vec<Target>,
}

/// The marked sections of a surface, in the order it shows them, and where
/// those drawn last are.
#[derive(Default)]
pub(super) struct Waits {
    marked: Vec<Marked>,
    places: Rc<RefCell<HashMap<Target, Bounds<Pixels>>>>,
    /// Where the surface is.
    top: Rc<Cell<Option<Bounds<Pixels>>>>,
}

impl Waits {
    pub(super) fn read(&mut self, tree: Option<&SurfaceTree>) {
        self.marked.clear();
        if let Some(tree) = tree {
            mark(&tree.root, None, &mut self.marked);
        }
    }

    /// The surface is about to be drawn anew.
    pub(super) fn redraws(&self) {
        self.places.borrow_mut().clear();
        self.top.set(None);
    }

    pub(super) fn notes_top(
        &self,
    ) -> impl Fn(Bounds<Pixels>, &mut Window, &mut App) + use<> + 'static {
        let top = Rc::clone(&self.top);
        move |bounds, _, _| top.set(Some(bounds))
    }

    /// Notes where the marked `section` is drawn.
    pub(super) fn notes(
        &self,
        section: Target,
    ) -> impl Fn(Bounds<Pixels>, &mut Window, &mut App) + use<> + 'static {
        let places = Rc::clone(&self.places);
        move |bounds, _, _| {
            places.borrow_mut().insert(section.clone(), bounds);
        }
    }
}

/// Adds the marked sections of `node` to `found`; `within` is the one it is
/// in. One shown in two places is one.
fn mark(node: &Node, mut within: Option<usize>, found: &mut Vec<Marked>) {
    if let Node::Collapsible(section) = node {
        if section.waits {
            let known = found
                .iter()
                .position(|marked| marked.section == section.target);
            within = Some(known.unwrap_or_else(|| {
                found.push(Marked {
                    section: section.target.clone(),
                    controls: Vec::new(),
                });
                found.len() - 1
            }));
        }
    }
    if let Some((marked, (target, _))) = within.zip(control(node)) {
        found[marked].controls.push(target.clone());
    }
    for child in node.children() {
        mark(child, within, found);
    }
}

/// What shows a node that is in it.
enum Shows {
    Section(Target),
    Tab(Target, usize),
    /// A child of a list, by index.
    Row(Target, usize),
    Dialog(Dialog),
}

/// A dialog to open for what is in it.
pub(super) struct Dialog {
    pub(super) modal: Target,
    pub(super) id: SharedString,
    pub(super) title: SharedString,
}

/// What is to be open for `section` to be, itself last; whether `node` holds
/// it.
fn way_to(surface: &str, section: &Target, node: &Node, way: &mut Vec<Shows>) -> bool {
    let before = way.len();
    match node {
        Node::Collapsible(outer) => {
            way.push(Shows::Section(outer.target.clone()));
            if outer.target == *section {
                return true;
            }
        }
        Node::Tabs(tabs) => {
            for (ix, tab) in tabs.tabs.iter().enumerate() {
                way.push(Shows::Tab(tabs.target.clone(), ix));
                if (tab.body.as_ref()).is_some_and(|body| way_to(surface, section, body, way)) {
                    return true;
                }
                way.truncate(before);
            }
            return false;
        }
        Node::Stack(Stack {
            list: Some(list),
            children,
            ..
        }) => {
            for (at, child) in children.iter().enumerate() {
                way.push(Shows::Row(list.clone(), at));
                if way_to(surface, section, &child.node, way) {
                    return true;
                }
                way.truncate(before);
            }
            return false;
        }
        Node::Modal(modal) => way.push(Shows::Dialog(Dialog {
            modal: modal.target.clone(),
            id: element_id(surface, Part::Modal(&modal.target)),
            title: modal.trigger.text.clone().into(),
        })),
        _ => {}
    }
    if (node.children().into_iter()).any(|child| way_to(surface, section, child, way)) {
        return true;
    }
    way.truncate(before);
    false
}

impl SurfacePanel {
    /// Its parts that wait, in the order it shows them.
    pub(super) fn waiting(&self, call_waits: impl FnOnce() -> bool) -> Vec<PartId> {
        if self.waits.marked.is_empty()
            && call_waits()
            && !self.controls.values().any(|c| c.is_sent())
        {
            return vec![PartId {
                surface: self.surface.clone(),
                section: None,
            }];
        }
        (self.waits.marked.iter())
            .filter(|marked| !self.is_sent(&marked.controls))
            .map(|marked| PartId {
                surface: self.surface.clone(),
                section: Some(marked.section.clone()),
            })
            .collect()
    }

    pub(super) fn place(&self, part: &PartId) -> Option<PartPlace> {
        let surface = self.waits.top.get()?;
        let bounds = match &part.section {
            Some(section) => *self.waits.places.borrow().get(section)?,
            None => surface,
        };
        Some(PartPlace {
            bounds,
            down: bounds.top() - surface.top(),
        })
    }

    pub(super) fn title_focus(&self, part: &PartId) -> Option<FocusHandle> {
        let section = self.sections.get(part.section.as_ref()?)?;
        Some(section.focus.clone())
    }

    /// Opens the sections and tabs `part` is in, and itself, brings out its
    /// row of a long list, and returns the dialogs that are to be opened for
    /// it, outermost first.
    pub(super) fn reveal(
        &mut self,
        part: &PartId,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Vec<Dialog> {
        let mut dialogs = Vec::new();
        let (Some(section), Some(tree)) = (&part.section, &self.tree) else {
            return dialogs;
        };
        let mut way = Vec::new();
        way_to(&self.surface, section, &tree.root, &mut way);
        for shows in way {
            match shows {
                Shows::Section(target) => {
                    if let Some(section) = self.sections.get_mut(&target) {
                        section.open = true;
                    }
                }
                Shows::Tab(target, ix) => {
                    self.tabs.insert(target, ix);
                }
                Shows::Row(list, at) => self.show_row(&list, at, window, cx),
                Shows::Dialog(dialog) => dialogs.push(dialog),
            }
        }
        // Until it is drawn as it is now.
        self.waits.redraws();
        cx.notify();
        dialogs
    }
}
