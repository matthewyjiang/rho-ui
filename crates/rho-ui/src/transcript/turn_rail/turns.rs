//! Which turns the session has, for the rail: the prompts of the tree's
//! current path, and the loaded ones among them.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
};

use gpui_kit::SharedString;
use rho_ui_core::{Entry, Row, SessionTree, Timeline};

use super::index;

/// A turn of the session, loaded or not. Steers count as turns, since
/// neither the tree nor a replay tells one from a prompt.
pub(super) struct Turn {
    /// Its prompt's message.
    pub(super) id: SharedString,
    /// What the tree says of its prompt: the first 200 characters.
    pub(super) listed: String,
    pub(super) loaded: Option<Loaded>,
}

/// Where a loaded turn's prompt is.
#[derive(Clone, Copy)]
pub(super) struct Loaded {
    pub(super) entry: usize,
    pub(super) row: usize,
}

/// The session's turns, oldest first.
#[derive(Default)]
pub(super) struct Turns {
    pub(super) all: Vec<Turn>,
    /// Where on the rail turn 0 is: older turns that join take places before
    /// it, so the others keep theirs.
    pub(super) base: f32,
}

impl Turns {
    pub(super) fn index_of(&self, id: &str) -> Option<usize> {
        self.all.iter().position(|turn| turn.id == id)
    }

    /// Matches `tree` with the loaded `entries`. The user messages the tree
    /// doesn't list, which are those since it was read and a turn's second
    /// steer and later, go in their places among those it does.
    fn read(tree: Option<&SessionTree>, timeline: &Timeline, entries: &[Entry]) -> Vec<Turn> {
        let mut all: Vec<Turn> = tree
            .into_iter()
            .flat_map(SessionTree::rows)
            .filter(|row| row.on_current_path() && row.is_turn())
            .filter_map(|row| row.prompt())
            .map(|prompt| Turn {
                id: prompt.message.as_str().to_owned().into(),
                listed: prompt.text.clone(),
                loaded: None,
            })
            .collect();
        let listed: HashMap<SharedString, usize> = all
            .iter()
            .enumerate()
            .map(|(ix, turn)| (turn.id.clone(), ix))
            .collect();
        let loaded: Vec<(&str, Loaded)> = timeline
            .turns()
            .iter()
            .filter_map(|&row| {
                let Row::Message(entry) = timeline.rows()[row] else {
                    return None;
                };
                let Entry::User(message) = &entries[entry] else {
                    return None;
                };
                Some((message.id(), Loaded { entry, row }))
            })
            .collect();
        // Where the next unlisted one goes: before the first listed one that
        // is loaded, then after the one before it.
        let mut next = loaded
            .iter()
            .find_map(|(id, _)| listed.get(*id).copied())
            .unwrap_or(all.len());
        let mut added = 0;
        for (id, at) in loaded {
            if let Some(ix) = listed.get(id) {
                next = ix + added;
            } else {
                let turn = Turn {
                    id: id.to_owned().into(),
                    listed: String::new(),
                    loaded: None,
                };
                all.insert(next, turn);
                added += 1;
            }
            all[next].loaded = Some(at);
            next += 1;
        }
        // What is loaded reaches the conversation's end: turns after it are
        // gone, as when a rewind came after the tree was read.
        if let Some(last) = all.iter().rposition(|turn| turn.loaded.is_some()) {
            all.truncate(last + 1);
        }
        all
    }
}

/// The turns as last read, read again only once the tree or the loaded
/// prompts change.
#[derive(Default)]
pub(super) struct Known {
    last: RefCell<Option<Read>>,
    stale: Cell<bool>,
}

struct Read {
    /// The tree they were read from.
    tree: Option<Rc<SessionTree>>,
    turns: Rc<Turns>,
}

impl Known {
    /// Prompts came or went, or their rows moved.
    pub(super) fn changed(&self) {
        self.stale.set(true);
    }

    pub(super) fn turns(
        &self,
        tree: Option<&Rc<SessionTree>>,
        timeline: &Timeline,
        entries: &[Entry],
    ) -> Rc<Turns> {
        let mut last = self.last.borrow_mut();
        let stale = self.stale.take();
        if let Some(last) = last.as_ref().filter(|_| !stale) {
            if last.tree.as_ref().map(Rc::as_ptr) == tree.map(Rc::as_ptr) {
                return Rc::clone(&last.turns);
            }
        }
        let all = Turns::read(tree.map(Rc::as_ref), timeline, entries);
        let base = last.as_ref().and_then(|Read { turns: was, .. }| {
            let first = was.all.first()?;
            let before = all.iter().position(|turn| turn.id == first.id)?;
            Some(was.base - index(before))
        });
        let turns = Rc::new(Turns {
            all,
            base: base.unwrap_or_default(),
        });
        *last = Some(Read {
            tree: tree.cloned(),
            turns: Rc::clone(&turns),
        });
        turns
    }
}
