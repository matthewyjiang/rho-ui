//! A session's conversation tree, as `rho/session/tree` lists it: one row
//! for each prompt, the row the conversation continues from, and what a
//! transcript asks of it: the versions of a prompt (the rows that follow the
//! same row), and the row to select to show one.

use std::collections::HashMap;

use rho_protocol::{
    SessionTreeResponse, SessionTreeRow, TreeNodeId, TreePrompt, TreeRowContent, TurnCheckpoint,
};

use crate::{Compaction, HandoffMove};

/// A session's tree with each row's place in it. [`TreeRow`]s borrow it, so a
/// row of one read can't be asked about in another.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SessionTree {
    /// Depth first, as the daemon listed them: each row before the rows that
    /// follow it, and rows that follow the same one oldest first.
    nodes: Vec<Node>,
    index: HashMap<TreeNodeId, usize>,
    /// Index into `nodes` of the row the conversation continues from.
    current: Option<usize>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Node {
    row: SessionTreeRow,
    parent: Option<usize>,
    /// The rows that follow it, oldest first.
    children: Vec<usize>,
    depth: usize,
    on_current_path: bool,
}

/// One row of a [`SessionTree`], with its place in it.
#[derive(Clone, Copy, Debug)]
pub struct TreeRow<'tree> {
    tree: &'tree SessionTree,
    at: usize,
}

impl PartialEq for TreeRow<'_> {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self.tree, other.tree) && self.at == other.at
    }
}

impl Eq for TreeRow<'_> {}

/// A row as [`SessionTree::outline`] lists it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Outlined<'tree> {
    /// The row.
    pub row: TreeRow<'tree>,
    /// How many branches in from the current path's line it is.
    pub indent: usize,
    /// Whether a branch starts at it: it is one of the rows that follow a
    /// row, but not the one that row's line goes on with.
    pub branches: bool,
}

/// The versions of a prompt: the turn rows that follow the same row, oldest
/// first, and which of them was asked about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Versions<'tree> {
    /// Each version's first row.
    pub rows: Vec<TreeRow<'tree>>,
    /// Index into `rows` of the version asked about.
    pub at: usize,
}

impl SessionTree {
    /// The tree in `response`. A row whose parent isn't listed before it is
    /// taken as a root.
    pub(crate) fn from_wire(response: SessionTreeResponse) -> Self {
        let mut index: HashMap<TreeNodeId, usize> = HashMap::with_capacity(response.rows.len());
        let mut nodes: Vec<Node> = Vec::with_capacity(response.rows.len());
        for row in response.rows {
            let parent = row
                .parent
                .as_ref()
                .and_then(|parent| index.get(parent).copied());
            let at = nodes.len();
            index.insert(row.id.clone(), at);
            if let Some(parent) = parent {
                nodes[parent].children.push(at);
            }
            nodes.push(Node {
                row,
                parent,
                children: Vec::new(),
                depth: parent.map_or(0, |parent| nodes[parent].depth + 1),
                on_current_path: false,
            });
        }
        let current = response
            .current
            .as_ref()
            .and_then(|id| index.get(id).copied());
        let mut on_path = current;
        while let Some(at) = on_path {
            nodes[at].on_current_path = true;
            on_path = nodes[at].parent;
        }
        Self {
            nodes,
            index,
            current,
        }
    }

    fn at(&self, at: usize) -> TreeRow<'_> {
        TreeRow { tree: self, at }
    }

    /// Every row, depth first.
    pub fn rows(&self) -> impl Iterator<Item = TreeRow<'_>> {
        (0..self.nodes.len()).map(|at| self.at(at))
    }

    /// Row `id`, if the tree has it.
    pub fn row(&self, id: &TreeNodeId) -> Option<TreeRow<'_>> {
        self.index.get(id).map(|&at| self.at(at))
    }

    /// The row the conversation continues from; `None` for a session that
    /// saved nothing.
    pub fn current(&self) -> Option<TreeRow<'_>> {
        self.current.map(|at| self.at(at))
    }

    /// Every row, as a list of the tree lists them: the current path down
    /// the left, and each branch it left after the row it split from, one
    /// further in. A row's line goes on with the row that follows it on the
    /// current path, or off it, with the newest; the others start branches,
    /// oldest first.
    pub fn outline(&self) -> Vec<Outlined<'_>> {
        // The row each row's line goes on with.
        let main = |children: &[usize]| {
            children
                .iter()
                .copied()
                .find(|&child| self.nodes[child].on_current_path)
                .or_else(|| children.last().copied())
        };
        // Each row to list, by index, with its indent and whether it starts
        // a branch; popped from the end, so pushed in reverse.
        let push = |stack: &mut Vec<(usize, usize, bool)>, children: &[usize], indent: usize| {
            let main = main(children);
            stack.extend(main.map(|at| (at, indent, false)));
            stack.extend(
                children
                    .iter()
                    .rev()
                    .filter(|&&child| Some(child) != main)
                    .map(|&child| (child, indent + 1, true)),
            );
        };
        let roots: Vec<usize> = (0..self.nodes.len())
            .filter(|&at| self.nodes[at].parent.is_none())
            .collect();
        let mut stack = Vec::with_capacity(self.nodes.len());
        push(&mut stack, &roots, 0);
        let mut outline = Vec::with_capacity(self.nodes.len());
        while let Some((at, indent, branches)) = stack.pop() {
            outline.push(Outlined {
                row: self.at(at),
                indent,
                branches,
            });
            push(&mut stack, &self.nodes[at].children, indent);
        }
        outline
    }

    /// The row of the prompt a transcript shows as the user message of id
    /// `message` ([`crate::UserMessage::id`]).
    pub fn row_of_message(&self, message: &str) -> Option<TreeRow<'_>> {
        self.rows().find(|row| {
            row.prompt()
                .is_some_and(|prompt| prompt.message.as_str() == message)
        })
    }
}

impl<'tree> TreeRow<'tree> {
    fn node(&self) -> &'tree Node {
        &self.tree.nodes[self.at]
    }

    /// Its last node: what [`crate::Daemon::select_node`] takes to continue
    /// after it.
    pub fn id(&self) -> &'tree TreeNodeId {
        &self.node().row.id
    }

    /// The row as the daemon sent it.
    pub fn wire(&self) -> &'tree SessionTreeRow {
        &self.node().row
    }

    /// How many rows it follows, from a root's 0.
    pub fn depth(&self) -> usize {
        self.node().depth
    }

    /// Whether the conversation runs through it: the current row, or one
    /// before it.
    pub fn on_current_path(&self) -> bool {
        self.node().on_current_path
    }

    /// The workspace checkpoints of the turns that started on it, oldest
    /// first: the prompt's turn first.
    pub fn checkpoints(&self) -> &'tree [TurnCheckpoint] {
        &self.node().row.checkpoints
    }

    /// The row it follows, if any.
    pub fn parent(&self) -> Option<Self> {
        self.node().parent.map(|at| self.tree.at(at))
    }

    /// Whether it is a turn: a prompt and what followed it, not the
    /// session's start, a compaction or a handoff.
    pub fn is_turn(&self) -> bool {
        matches!(self.node().row.content, TreeRowContent::Turn(_))
    }

    /// What its handoff moved the session between, and the context's size
    /// before and after it, if it is a handoff.
    pub fn handoff(&self) -> Option<(HandoffMove, Compaction)> {
        match &self.node().row.content {
            TreeRowContent::Compaction {
                counts,
                handoff: Some(handoff),
            } => Some((
                HandoffMove::from_wire(handoff),
                Compaction::from_wire(counts),
            )),
            _ => None,
        }
    }

    /// The prompt its turn started with, if it is a turn that has one.
    pub fn prompt(&self) -> Option<&'tree TreePrompt> {
        match &self.node().row.content {
            TreeRowContent::Turn(turn) => turn.prompt.as_ref(),
            _ => None,
        }
    }

    /// The versions of its prompt: the turn rows that follow the row it
    /// follows, itself among them. `None` for a row that is no turn, such as
    /// the session's start or a compaction.
    pub fn versions(&self) -> Option<Versions<'tree>> {
        if !self.is_turn() {
            return None;
        }
        let siblings: Vec<Self> = match self.parent() {
            Some(parent) => parent
                .node()
                .children
                .iter()
                .map(|&at| self.tree.at(at))
                .collect(),
            None => self
                .tree
                .rows()
                .filter(|row| row.parent().is_none())
                .collect(),
        };
        let rows: Vec<Self> = siblings.into_iter().filter(Self::is_turn).collect();
        let at = rows.iter().position(|row| row == self)?;
        Some(Versions { rows, at })
    }

    /// The row to select to show it and what followed it: the end of its
    /// newest branch, taking the newest row that follows each row.
    #[must_use]
    pub fn tip(&self) -> Self {
        let mut tip = *self;
        while let Some(&newest) = tip.node().children.last() {
            tip = self.tree.at(newest);
        }
        tip
    }
}

#[cfg(test)]
mod tests {
    use rho_protocol::{SessionTreeResponse, TreeNodeId};

    use super::{SessionTree, TreeRow};
    use crate::fake_daemon::{tree_start, tree_turn};

    /// The outline lists the current path down the left, and each branch
    /// it left after the row it split from, one further in, so the History
    /// tab draws each row in the place the user expects. A branch off a
    /// branch goes further in; off the current path, a row's line goes on
    /// with its newest branch.
    #[test]
    fn an_outline_lists_the_current_path_left_and_each_branch_under_its_row() {
        // start ─ a ─┬─ b ─ c          (current: c)
        //            └─ b2 ─┬─ d
        //                   └─ d2
        let tree = SessionTree::from_wire(SessionTreeResponse::new(
            vec![
                tree_start("start"),
                tree_turn("a", "start", None),
                tree_turn("b2", "a", None),
                tree_turn("d", "b2", None),
                tree_turn("d2", "b2", None),
                tree_turn("b", "a", None),
                tree_turn("c", "b", None),
            ],
            Some(TreeNodeId::new("c")),
        ));
        let outline: Vec<(&str, usize, bool)> = tree
            .outline()
            .iter()
            .map(|outlined| {
                (
                    outlined.row.id().as_str(),
                    outlined.indent,
                    outlined.branches,
                )
            })
            .collect();
        assert_eq!(
            outline,
            [
                ("start", 0, false),
                ("a", 0, false),
                ("b2", 1, true),
                ("d", 2, true),
                ("d2", 1, false),
                ("b", 0, false),
                ("c", 0, false),
            ]
        );

        // With no current row, each line goes on with its newest row, the
        // newest root's included.
        let tree = SessionTree::from_wire(SessionTreeResponse::new(
            vec![
                tree_start("old"),
                tree_turn("x", "old", None),
                tree_start("new"),
                tree_turn("y", "new", None),
                tree_turn("y2", "new", None),
            ],
            None,
        ));
        let outline: Vec<(&str, usize, bool)> = tree
            .outline()
            .iter()
            .map(|outlined| {
                (
                    outlined.row.id().as_str(),
                    outlined.indent,
                    outlined.branches,
                )
            })
            .collect();
        assert_eq!(
            outline,
            [
                ("old", 1, true),
                ("x", 1, false),
                ("new", 0, false),
                ("y", 1, true),
                ("y2", 0, false),
            ]
        );
    }

    /// The versions of a prompt are the turns that follow the same row, a
    /// version shows through the end of its newest branch, and the current
    /// path runs from the current row back to the root, so a transcript's
    /// switcher and message actions select the rows the user means. A row
    /// that is no turn has no versions.
    #[test]
    fn a_tree_says_each_prompts_versions_and_where_each_continues() {
        // start ─ a ─┬─ b ─ c
        //            └─ b2 ─┬─ d
        //                   └─ d2   (current: c)
        let tree = SessionTree::from_wire(SessionTreeResponse::new(
            vec![
                tree_start("start"),
                tree_turn("a", "start", None),
                tree_turn("b", "a", None),
                tree_turn("c", "b", None),
                tree_turn("b2", "a", None),
                tree_turn("d", "b2", None),
                tree_turn("d2", "b2", None),
            ],
            Some(TreeNodeId::new("c")),
        ));
        let row = |id: &str| tree.row(&TreeNodeId::new(id)).unwrap();
        let versions = |of: &str| {
            row(of).versions().map(|versions| {
                let ids: Vec<&str> = versions.rows.iter().map(|row| row.id().as_str()).collect();
                (ids, versions.at)
            })
        };
        let path: Vec<&str> = tree
            .rows()
            .filter(TreeRow::on_current_path)
            .map(|row| row.id().as_str())
            .collect();

        assert_eq!(
            (
                versions("b2"),
                versions("a"),
                versions("start"),
                row("b2").tip().id().as_str(),
                row("b").tip().id().as_str(),
                path,
                tree.row_of_message("d").map(|row| row.id().as_str()),
                row("d2").depth(),
            ),
            (
                Some((vec!["b", "b2"], 1)),
                Some((vec!["a"], 0)),
                None,
                "d2",
                "c",
                vec!["start", "a", "b", "c"],
                Some("d"),
                3,
            )
        );
    }
}
