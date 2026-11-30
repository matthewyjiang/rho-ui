//! The fake daemon's conversation trees (`rho/session/tree`), rewind
//! previews (`rho/session/rewind/preview`), and the changes that move a
//! session's conversation (`select_node`, `rewind_workspace_at`).
//!
//! A test gives a session its tree with [`FakeDaemon::set_tree`], built
//! with [`tree_start`] and [`tree_turn`]; a session has none until then, as
//! one that saved nothing. As rho's daemon, it reads the tree and previews
//! between turns only (`SessionBusy`), of a session some client follows
//! (`SessionNotLoaded`). [`FakeDaemon::tree_changes`] says what clients
//! asked for.
//!
//! A preview plans every checkpoint at or after the one asked about on the
//! current path, one file each: restored, or left as a conflict for a
//! checkpoint [`FakeDaemon::conflict_checkpoint`] marked, which keeps the
//! conversation where it is. A rewind held to a tip the conversation moved
//! on from is `ConversationMoved`. Otherwise it says what became of the
//! files in a notice, and, as rho's daemon, only when every file went back
//! moves the conversation to before the turn and detaches every client as
//! fallen behind (without replaying another conversation); a select of a
//! node always does.

use rho_protocol::methods::{
    RewindAction, RewindConversation, RewindFile, SessionRewindPreviewParams,
    SessionRewindPreviewResponse, SessionTreeParams, SessionTreeResponse, SessionTreeRow,
    TreePrompt, TreeRowContent, TreeTurn, TurnCheckpoint,
};
use std::collections::BTreeSet;

use rho_protocol::{ErrorCode, MessageId, RpcError, SessionEvent, TreeNodeId};

use super::{FakeDaemon, FakeSession, State, UiSessionId};

/// A session's start, row `id`: the root of a tree.
pub fn tree_start(id: &str) -> SessionTreeRow {
    SessionTreeRow::new(
        TreeNodeId::new(id),
        None,
        None,
        TreeRowContent::SessionStart,
        Vec::new(),
    )
}

/// A prompt's row `id` after row `parent`: its text is `id` and its user
/// message `m-{id}`, and `checkpoint`, if any, is its turn's workspace
/// checkpoint, of one file.
pub fn tree_turn(id: &str, parent: &str, checkpoint: Option<&str>) -> SessionTreeRow {
    let prompt = TreePrompt::new(MessageId::new(format!("m-{id}")), id.to_owned());
    SessionTreeRow::new(
        TreeNodeId::new(id),
        Some(TreeNodeId::new(parent)),
        None,
        TreeRowContent::Turn(TreeTurn::new(Some(prompt), None)),
        checkpoint
            .map(|checkpoint| TurnCheckpoint::new(TreeNodeId::new(checkpoint), 1, Vec::new()))
            .into_iter()
            .collect(),
    )
}

/// A session's tree, as a test set it and its clients' changes left it.
#[derive(Debug, Default)]
pub(super) struct FakeTree {
    rows: Vec<SessionTreeRow>,
    current: Option<TreeNodeId>,
    changes: Vec<TreeChange>,
    /// Checkpoints whose file a rewind leaves as a conflict.
    conflicts: BTreeSet<TreeNodeId>,
}

/// A change of a session's conversation node that a client asked for and
/// the daemon applied.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TreeChange {
    /// `select_node` of this row.
    Select(TreeNodeId),
    /// `rewind_workspace_at` of this checkpoint.
    Rewind(TreeNodeId),
}

/// A rewind of a checkpoint, as the tree is now.
struct Plan {
    /// The checkpoints on the current path at or after it, oldest first.
    turns: Vec<TreeNodeId>,
    /// The conversation's current row.
    tip: TreeNodeId,
    /// The row before the one its turn started on.
    before: Option<TreeNodeId>,
    /// Whether every file goes back, which moves the conversation.
    restores_fully: bool,
}

impl FakeTree {
    fn row(&self, id: &TreeNodeId) -> Option<&SessionTreeRow> {
        self.rows.iter().find(|row| &row.id == id)
    }

    /// The rewind of `checkpoint`; `None` when it isn't on the current path.
    fn plan(&self, checkpoint: &TreeNodeId) -> Option<Plan> {
        let tip = self.current.clone()?;
        let mut path = Vec::new();
        let mut at = self.row(&tip);
        while let Some(row) = at {
            path.push(row);
            at = row.parent.as_ref().and_then(|parent| self.row(parent));
        }
        path.reverse();
        let from = path
            .iter()
            .position(|row| row.checkpoints.iter().any(|taken| &taken.id == checkpoint))?;
        let turns: Vec<TreeNodeId> = path[from..]
            .iter()
            .flat_map(|row| &row.checkpoints)
            .map(|taken| taken.id.clone())
            .skip_while(|taken| taken != checkpoint)
            .collect();
        Some(Plan {
            restores_fully: !turns.iter().any(|turn| self.conflicts.contains(turn)),
            turns,
            tip,
            before: path[from].parent.clone(),
        })
    }
}

fn not_on_branch(checkpoint: &TreeNodeId) -> RpcError {
    RpcError::new(
        ErrorCode::InvalidParams,
        format!("checkpoint '{checkpoint}' is not on the conversation's current branch"),
    )
}

impl FakeSession {
    /// Moves the conversation to `node` and detaches every client, as rho
    /// does after a change of node.
    fn move_to(&mut self, node: Option<TreeNodeId>) {
        self.tree.current = node;
        self.fall_behind();
    }

    /// Applies `select_node`.
    pub(super) fn select_node(&mut self, node: &str) -> Result<(), RpcError> {
        let node = TreeNodeId::new(node);
        if self.tree.row(&node).is_none() {
            return Err(RpcError::new(
                ErrorCode::InvalidParams,
                format!("the session's tree has no node '{node}'"),
            ));
        }
        self.tree.changes.push(TreeChange::Select(node.clone()));
        self.move_to(Some(node));
        Ok(())
    }

    /// Applies `rewind_workspace_at`, held to `tip`.
    pub(super) fn rewind_at(
        &mut self,
        checkpoint: TreeNodeId,
        tip: &TreeNodeId,
    ) -> Result<(), RpcError> {
        if self.tree.current.as_ref() != Some(tip) {
            return Err(RpcError::new(
                ErrorCode::ConversationMoved,
                format!("the conversation moved on from '{tip}' since the rewind was previewed; preview it again"),
            ));
        }
        let plan = self
            .tree
            .plan(&checkpoint)
            .ok_or_else(|| not_on_branch(&checkpoint))?;
        self.tree.changes.push(TreeChange::Rewind(checkpoint));
        // The replay a reattach gets carries the notice.
        self.publish(SessionEvent::Notice {
            text: if plan.restores_fully {
                "workspace rewind audit; conversation restored to before the turn".to_owned()
            } else {
                "workspace rewind audit; conflicts left the conversation where it is".to_owned()
            },
        });
        if plan.restores_fully {
            self.move_to(plan.before);
        }
        Ok(())
    }
}

impl State {
    /// Answers `rho/session/tree`.
    pub(super) fn session_tree(
        &mut self,
        params: &SessionTreeParams,
    ) -> Result<SessionTreeResponse, RpcError> {
        let session = self.session(&params.session)?;
        session.between_turns()?;
        Ok(SessionTreeResponse::new(
            session.tree.rows.clone(),
            session.tree.current.clone(),
        ))
    }

    /// Answers `rho/session/rewind/preview`.
    pub(super) fn rewind_preview(
        &mut self,
        params: &SessionRewindPreviewParams,
    ) -> Result<SessionRewindPreviewResponse, RpcError> {
        let session = self.session(&params.session)?;
        session.between_turns()?;
        let Plan {
            turns,
            tip,
            before,
            restores_fully,
        } = session
            .tree
            .plan(&params.checkpoint)
            .ok_or_else(|| not_on_branch(&params.checkpoint))?;
        let files = turns
            .iter()
            .map(|turn| {
                let path = session.cwd.join(format!("{turn}.txt"));
                let action = if session.tree.conflicts.contains(turn) {
                    RewindAction::Conflict
                } else {
                    RewindAction::Restore
                };
                RewindFile::new(path, action, None)
            })
            .collect();
        let conversation = match before {
            Some(to) if restores_fully => RewindConversation::Moves { to },
            _ => RewindConversation::Stays,
        };
        Ok(SessionRewindPreviewResponse::new(
            turns,
            tip,
            0,
            files,
            Vec::new(),
            conversation,
        ))
    }
}

impl FakeDaemon {
    /// Gives `session` the tree `rows`, depth first as rho lists them, with
    /// the conversation at row `current`.
    ///
    /// # Panics
    ///
    /// If the daemon has no such session: the test has a bug.
    pub fn set_tree(&self, session: &UiSessionId, rows: Vec<SessionTreeRow>, current: &str) {
        let mut state = self.service.lock();
        let session = state
            .sessions
            .get_mut(session.as_str())
            .unwrap_or_else(|| panic!("no session {}", session.as_str()));
        session.tree.rows = rows;
        session.tree.current = Some(TreeNodeId::new(current));
    }

    /// Moves `session`'s conversation to row `current` behind its clients'
    /// backs, as another client's `select_node` or a turn's end does, and
    /// leaves them attached.
    pub fn move_tree_tip(&self, session: &UiSessionId, current: &str) {
        let mut state = self.service.lock();
        if let Some(session) = state.sessions.get_mut(session.as_str()) {
            session.tree.current = Some(TreeNodeId::new(current));
        }
    }

    /// Has a rewind leave `checkpoint`'s file as a conflict, as when someone
    /// edited it since its turn, so the conversation stays where it is.
    pub fn conflict_checkpoint(&self, session: &UiSessionId, checkpoint: &str) {
        let mut state = self.service.lock();
        if let Some(session) = state.sessions.get_mut(session.as_str()) {
            session.tree.conflicts.insert(TreeNodeId::new(checkpoint));
        }
    }

    /// The changes of node `session`'s clients asked for that it applied,
    /// oldest first.
    pub fn tree_changes(&self, session: &UiSessionId) -> Vec<TreeChange> {
        self.service
            .lock()
            .sessions
            .get(session.as_str())
            .map(|session| session.tree.changes.clone())
            .unwrap_or_default()
    }
}
