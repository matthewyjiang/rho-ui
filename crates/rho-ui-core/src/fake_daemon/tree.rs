//! The fake daemon's conversation trees (`rho/session/tree`), rewind
//! previews (`rho/session/rewind/preview`), and what moves a session's
//! conversation (`select_node`, `rho/session/rewind`).
//!
//! A test gives a session its tree with [`FakeDaemon::set_tree`], built
//! with [`tree_start`] and [`tree_turn`]; a session has none until then, as
//! one that saved nothing. As rho's daemon, it previews between turns only
//! (`SessionBusy`), of a session some client follows (`SessionNotLoaded`),
//! and reads the tree then too, or always as [`TreeReads`] says.
//! [`FakeDaemon::tree_changes`] says what clients asked for.
//!
//! A preview plans every checkpoint at or after the one asked about on the
//! current path, one file each: restored, or left as a conflict for a
//! checkpoint [`FakeDaemon::conflict_checkpoint`] marked, which keeps the
//! conversation where it is. A rewind held to a tip the conversation moved
//! on from is `ConversationMoved`. Otherwise it answers with what became of
//! each file and of the conversation, says so in a notice too, and, as
//! rho's daemon, only when every file went back moves the conversation to
//! before the turn and detaches every client as fallen behind (without
//! replaying another conversation); a select of a node always does.

use rho_protocol::methods::{
    RewindAction, RewindConversation, RewindFile, RewoundConversation, RewoundFile,
    RewoundFileResult, SessionRewindParams, SessionRewindPreviewParams,
    SessionRewindPreviewResponse, SessionRewindResponse, SessionTreeParams, SessionTreeResponse,
    SessionTreeRow, TreePrompt, TreeRowContent, TreeTurn, TurnCheckpoint,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

use rho_protocol::{
    methods::ModelRef, AgentRuntime, ContextHandoff, ErrorCode, HandoffSide, MessageId, RpcError,
    SessionCapability, SessionEvent, StreamEvent, TreeNodeId,
};

use super::{FakeDaemon, FakeSession, State, UiSessionId};

/// When the fake answers `rho/session/tree`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TreeReads {
    /// Between a loaded session's turns only, as rho up to 3.31:
    /// `SessionBusy` during one, and `SessionNotLoaded` unloaded.
    BetweenTurns,
    /// During a turn and unloaded too, then without checkpoints, as rho
    /// 3.32.
    Always,
}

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

/// A prompt's row `id` after row `parent`: its text and its user message's
/// ID are `id` too, so a session whose transcript replays a message of that
/// ID shows it as the row's prompt. `checkpoint`, if any, is its turn's
/// workspace checkpoint, of one file.
pub fn tree_turn(id: &str, parent: &str, checkpoint: Option<&str>) -> SessionTreeRow {
    let prompt = TreePrompt::new(MessageId::new(id), id.to_owned());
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

/// A handoff's row `id` after row `parent`, from model `from` to model
/// `to` on rho's own loop, each a provider and model, shrinking the
/// context as [`super::COMPACTED`] says, with [`super::HANDOFF_SUMMARY`].
pub fn tree_handoff(
    id: &str,
    parent: &str,
    from: (&str, &str),
    to: (&str, &str),
) -> SessionTreeRow {
    let side = |(provider, model): (&str, &str)| {
        HandoffSide::new(
            AgentRuntime::Rho,
            Some(ModelRef {
                provider: provider.to_owned(),
                model: model.to_owned(),
            }),
        )
    };
    SessionTreeRow::new(
        TreeNodeId::new(id),
        Some(TreeNodeId::new(parent)),
        None,
        TreeRowContent::Compaction {
            counts: super::COMPACTED,
            handoff: Some(
                ContextHandoff::new(side(from), side(to)).with_summary(super::HANDOFF_SUMMARY),
            ),
        },
        Vec::new(),
    )
}

/// A session's tree, as a test set it and its clients' changes left it.
#[derive(Debug, Default)]
pub(super) struct FakeTree {
    rows: Vec<SessionTreeRow>,
    current: Option<TreeNodeId>,
    changes: Vec<TreeChange>,
    replays: BTreeMap<TreeNodeId, Vec<StreamEvent>>,
    /// Checkpoints whose file a rewind leaves as a conflict.
    conflicts: BTreeSet<TreeNodeId>,
}

/// A change of a session's conversation node that a client asked for and
/// the daemon applied.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TreeChange {
    /// `select_node` of this row.
    Select(TreeNodeId),
    /// `rho/session/rewind` of this checkpoint.
    Rewind(TreeNodeId),
}

/// A rewind of a checkpoint, as the tree is now.
struct Plan {
    /// The checkpoints on the current path at or after it, oldest first.
    turns: Vec<TreeNodeId>,
    /// The conversation's current row.
    tip: TreeNodeId,
    /// The row the conversation returns to when every file goes back:
    /// the one before the row its turn started on, which a turn's row
    /// always has (the session's start, at least). `None` when a file stays.
    moves_to: Option<TreeNodeId>,
    /// One file per turn, in `cwd`, with what the rewind does to it.
    files: Vec<(PathBuf, RewindAction)>,
}

impl FakeTree {
    fn row(&self, id: &TreeNodeId) -> Option<&SessionTreeRow> {
        self.rows.iter().find(|row| &row.id == id)
    }

    /// The rewind of `checkpoint` of a session in `cwd`; `None` when it
    /// isn't on the current path.
    fn plan(&self, checkpoint: &TreeNodeId, cwd: &Path) -> Option<Plan> {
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
        let files: Vec<_> = turns
            .iter()
            .map(|turn| {
                let action = if self.conflicts.contains(turn) {
                    RewindAction::Conflict
                } else {
                    RewindAction::Restore
                };
                (cwd.join(format!("{turn}.txt")), action)
            })
            .collect();
        let restores_fully = files
            .iter()
            .all(|(_, action)| *action == RewindAction::Restore);
        Some(Plan {
            moves_to: path[from].parent.clone().filter(|_| restores_fully),
            turns,
            tip,
            files,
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
    /// does after a change of node. A node with a saved transcript
    /// ([`FakeDaemon::replay_before_prompt`]) swaps it in on a new stream,
    /// saving the one it leaves for the node it moved from.
    fn move_to(&mut self, node: TreeNodeId) {
        if let Some(history) = self.tree.replays.remove(&node) {
            let previous = std::mem::replace(&mut self.history, history);
            if let Some(from) = self.tree.current.clone() {
                self.tree.replays.insert(from, previous);
            }
            self.live_seq = self.history.last().map_or(0, |event| event.seq.0);
            self.stream_generation += 1;
            // Another branch's saves, which the load saves again.
            self.saves.clear();
            self.saved_events = 0;
            self.forget_handoffs();
            self.reload();
        }
        self.tree.current = Some(node);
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
        self.move_to(node);
        Ok(())
    }

    /// Applies `rho/session/rewind` of `checkpoint`, held to `tip`.
    fn rewind(
        &mut self,
        checkpoint: TreeNodeId,
        tip: &TreeNodeId,
    ) -> Result<SessionRewindResponse, RpcError> {
        if self.tree.current.as_ref() != Some(tip) {
            return Err(RpcError::new(
                ErrorCode::ConversationMoved,
                format!("the conversation moved on from '{tip}' since the rewind was previewed; preview it again"),
            ));
        }
        let Plan {
            turns,
            moves_to,
            files,
            ..
        } = self
            .tree
            .plan(&checkpoint, &self.cwd)
            .ok_or_else(|| not_on_branch(&checkpoint))?;
        self.tree.changes.push(TreeChange::Rewind(checkpoint));
        // The replay a reattach gets carries the notice.
        self.publish(SessionEvent::Notice {
            text: if moves_to.is_some() {
                "workspace rewind audit; conversation restored to before the turn".to_owned()
            } else {
                "workspace rewind audit; conflicts left the conversation where it is".to_owned()
            },
        });
        let files = files
            .into_iter()
            .map(|(path, action)| {
                let result = match action {
                    RewindAction::Restore => RewoundFileResult::Written,
                    _ => RewoundFileResult::Left,
                };
                RewoundFile::new(path, action, result)
            })
            .collect();
        let conversation = match moves_to {
            Some(to) => {
                self.move_to(to.clone());
                RewoundConversation::Moved { to }
            }
            None => RewoundConversation::Stayed,
        };
        Ok(SessionRewindResponse::new(
            turns,
            files,
            Vec::new(),
            0,
            conversation,
        ))
    }
}

impl State {
    /// Answers `rho/session/tree`.
    pub(super) fn session_tree(
        &mut self,
        params: &SessionTreeParams,
    ) -> Result<SessionTreeResponse, RpcError> {
        let reads = self.on_demand.tree;
        let session = self.session(&params.session)?;
        session.require(SessionCapability::Rewind)?;
        let mut rows = session.tree.rows.clone();
        if params.full_text.is_none() {
            for row in &mut rows {
                if let TreeRowContent::Turn(turn) = &mut row.content {
                    if let Some(prompt) = &mut turn.prompt {
                        // The summary tree only has the first 200 characters.
                        if let Some((cut, _)) = prompt.text.char_indices().nth(200) {
                            prompt.text.truncate(cut);
                            prompt.text.push('…');
                        }
                    }
                }
            }
        }
        if let Err(error) = session.between_turns() {
            if reads == TreeReads::BetweenTurns {
                return Err(error);
            }
            for row in &mut rows {
                row.checkpoints.clear();
            }
        }
        Ok(SessionTreeResponse::new(rows, session.tree.current.clone()))
    }

    /// Answers `rho/session/rewind/preview`.
    pub(super) fn rewind_preview(
        &mut self,
        params: &SessionRewindPreviewParams,
    ) -> Result<SessionRewindPreviewResponse, RpcError> {
        let session = self.session(&params.session)?;
        session.require(SessionCapability::Rewind)?;
        session.between_turns()?;
        let Plan {
            turns,
            tip,
            moves_to,
            files,
        } = session
            .tree
            .plan(&params.checkpoint, &session.cwd)
            .ok_or_else(|| not_on_branch(&params.checkpoint))?;
        let files = files
            .into_iter()
            .map(|(path, action)| RewindFile::new(path, action, None))
            .collect();
        let conversation = match moves_to {
            Some(to) => RewindConversation::Moves { to },
            None => RewindConversation::Stays,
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

    /// Answers `rho/session/rewind`.
    pub(super) fn rewind(
        &mut self,
        params: SessionRewindParams,
    ) -> Result<SessionRewindResponse, RpcError> {
        let session = self.session(&params.session)?;
        session.require(SessionCapability::Rewind)?;
        session.rewind(params.checkpoint, &params.tip)
    }
}

impl FakeDaemon {
    /// When `rho/session/tree` answers from now on.
    pub fn tree_reads(&self, reads: TreeReads) {
        self.service.lock().on_demand.tree = reads;
    }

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

    /// Makes selecting `node` replay the saved transcript before `prompt`.
    /// The node moved away from can then be selected to replay its full history.
    ///
    /// # Panics
    ///
    /// If the session or its saved prompt is missing.
    pub fn replay_before_prompt(&self, session: &UiSessionId, node: &str, prompt: &str) {
        let mut state = self.service.lock();
        let session = state
            .sessions
            .get_mut(session.as_str())
            .expect("session exists");
        let end = session.history.iter().position(|event| {
            matches!(&event.event, SessionEvent::UserMessage { message, .. } if message.as_str() == prompt)
        }).expect("saved prompt exists");
        session
            .tree
            .replays
            .insert(TreeNodeId::new(node), session.history[..end].to_vec());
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
            .map_or_default(|session| session.tree.changes.clone())
    }
}
