//! A session's conversation tree (`rho/session/tree`), what rewinding one of
//! its workspace checkpoints would do (`rho/session/rewind/preview`), and the
//! two changes they let a client offer: continuing from another node of the
//! tree, and rewinding the workspace to a checkpoint (`rho/session/rewind`).

use rho_protocol::methods::{
    self, SessionRewindParams, SessionRewindPreviewParams, SessionRewindPreviewResponse,
    SessionRewindResponse, SessionTreeParams,
};
use rho_protocol::{ClientError, ErrorCode, SessionChange, SessionConfigureParams, TreeNodeId};

use super::{Daemon, DaemonError, SessionId};
use crate::session_tree::SessionTree;

/// Why the tree, a rewind preview, or a change of node got no answer.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum TreeError {
    /// A turn, or another job, is writing the session (`SessionBusy`): the
    /// daemon previews between turns only, as rho before 3.32 reads the
    /// tree. Ask again once it ends.
    #[error("the session is busy")]
    Busy,
    /// The daemon has not loaded the session (`SessionNotLoaded`), as for
    /// one no client follows. Rho from 3.32 reads its tree all the same.
    #[error("Rho has not loaded the session")]
    NotLoaded,
    /// The daemon is from before rho 3.9 (`MethodNotFound`): it lists no
    /// tree, previews no rewind, and rewinds nothing as previewed until its
    /// rho is updated.
    #[error("its machine's Rho is too old for a session's history and rewinds")]
    Unserved,
    /// The conversation moved on since the preview the rewind was held to
    /// (`ConversationMoved`), so nothing changed. Preview it again.
    #[error("the conversation moved on since the rewind was previewed")]
    Moved,
    /// The daemon refused the node or checkpoint (`InvalidParams`): one the
    /// session doesn't have, a checkpoint off the conversation's current
    /// branch, a session in plan mode, or one that saved nothing. Holds the
    /// daemon's message, which is meant for people.
    #[error("{0}")]
    Refused(String),
    /// Any other failure: an unknown session, or the connection is gone.
    #[error(transparent)]
    Daemon(#[from] DaemonError),
}

/// What rewinding a checkpoint would do, as the daemon planned it against
/// the files as they were: [`Daemon::rewind_workspace`] takes it, and
/// undoes exactly the turns it lists.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RewindPreview {
    session: SessionId,
    checkpoint: TreeNodeId,
    plan: SessionRewindPreviewResponse,
}

impl RewindPreview {
    /// The session it previews a rewind of.
    pub fn session(&self) -> &SessionId {
        &self.session
    }

    /// The checkpoint asked about, whose turn is the first the rewind undoes.
    pub fn checkpoint(&self) -> &TreeNodeId {
        &self.checkpoint
    }

    /// The turns it undoes and what becomes of each file and of the
    /// conversation.
    pub fn plan(&self) -> &SessionRewindPreviewResponse {
        &self.plan
    }
}

/// Reads the refusals that mean something here from the error code, before
/// [`DaemonError`] folds every refusal into one.
fn refusal(error: ClientError) -> TreeError {
    match error.error_code() {
        Some(ErrorCode::SessionBusy) => TreeError::Busy,
        Some(ErrorCode::SessionNotLoaded) => TreeError::NotLoaded,
        Some(ErrorCode::MethodNotFound) => TreeError::Unserved,
        Some(ErrorCode::ConversationMoved) => TreeError::Moved,
        // The daemon's message, which `DaemonError::Refused` holds as is.
        Some(ErrorCode::InvalidParams) => TreeError::Refused(DaemonError::from(error).to_string()),
        _ => TreeError::Daemon(error.into()),
    }
}

impl Daemon {
    /// `session`'s conversation tree, as last saved. Rho from 3.32 also
    /// reads it during a turn, and without loading a session that isn't
    /// loaded; it then names no checkpoints. Read it again after a turn
    /// ends, after a reset replay, and after a change of node.
    ///
    /// # Errors
    ///
    /// From a rho older than 3.32, [`TreeError::Busy`] while a turn runs and
    /// [`TreeError::NotLoaded`] for a session the daemon has not loaded;
    /// [`TreeError::Unserved`] from one older than 3.9, and
    /// [`TreeError::Daemon`] for an unknown session or if the connection is
    /// gone.
    pub async fn session_tree(&self, session: &SessionId) -> Result<SessionTree, TreeError> {
        let response = self
            .client
            .request::<methods::SessionTree>(&SessionTreeParams::new(session.to_wire()))
            .await
            .map_err(refusal)?;
        Ok(SessionTree::from_wire(response))
    }

    /// The History panel needs all prompt text, including on other branches.
    /// The transcript and turn rail keep using the compact tree.
    ///
    /// # Errors
    ///
    /// As [`Self::session_tree`], or [`TreeError::Moved`] if the conversation
    /// changed between pages.
    pub async fn history_tree(&self, session: &SessionId) -> Result<SessionTree, TreeError> {
        use rho_protocol::{TreeRowContent, TreeTextPage};
        let params = SessionTreeParams::new(session.to_wire());
        let mut tree = self
            .client
            .request::<methods::SessionTree>(&params.clone().with_full_text(TreeTextPage::first()))
            .await
            .map_err(refusal)?;
        while let Some(cursor) = tree.next.take() {
            let query = params
                .clone()
                .with_full_text(TreeTextPage::from_cursor(cursor.clone()));
            let page = self
                .client
                .request::<methods::SessionTree>(&query)
                .await
                .map_err(refusal)?;
            if page.current != tree.current
                || page.rows.first().map(|row| &row.id) != Some(&cursor.row)
                || page.next.as_ref() == Some(&cursor)
            {
                return Err(TreeError::Moved);
            }
            let mut rows = page.rows.into_iter();
            if cursor.offset != 0 {
                let last = tree
                    .rows
                    .last_mut()
                    .filter(|row| row.id == cursor.row)
                    .ok_or(TreeError::Moved)?;
                let (TreeRowContent::Turn(turn), Some(TreeRowContent::Turn(part))) =
                    (&mut last.content, rows.next().map(|r| r.content))
                else {
                    return Err(TreeError::Moved);
                };
                let prompt = turn.prompt.as_mut().ok_or(TreeError::Moved)?;
                if u64::try_from(prompt.text.len()).ok() != Some(cursor.offset) {
                    return Err(TreeError::Moved);
                }
                prompt
                    .text
                    .push_str(&part.prompt.ok_or(TreeError::Moved)?.text);
            }
            tree.rows.extend(rows);
            tree.next = page.next;
        }
        Ok(SessionTree::from_wire(tree))
    }

    /// What rewinding `checkpoint` would do to `session`'s files as they are
    /// now, and to its conversation, writing nothing.
    ///
    /// # Errors
    ///
    /// As [`Self::session_tree`], and [`TreeError::Refused`] for a
    /// checkpoint the session doesn't have or that is off the
    /// conversation's current branch, or a session in plan mode.
    pub async fn rewind_preview(
        &self,
        session: &SessionId,
        checkpoint: &TreeNodeId,
    ) -> Result<RewindPreview, TreeError> {
        let params = SessionRewindPreviewParams::new(session.to_wire(), checkpoint.clone());
        let plan = self
            .client
            .request::<methods::SessionRewindPreview>(&params)
            .await
            .map_err(refusal)?;
        Ok(RewindPreview {
            session: session.clone(),
            checkpoint: checkpoint.clone(),
            plan,
        })
    }

    /// Continues `session`'s conversation from `node`, a row of its tree:
    /// later turns branch from it. The daemon then detaches every client
    /// with a lag, and attaching again replays the conversation up to
    /// `node`. Waits for a turn under way to end.
    ///
    /// # Errors
    ///
    /// [`TreeError::Refused`] for a node the tree doesn't hold,
    /// [`TreeError::NotLoaded`], and [`TreeError::Daemon`] otherwise.
    pub async fn select_node(
        &self,
        session: &SessionId,
        node: &TreeNodeId,
    ) -> Result<(), TreeError> {
        let params = SessionConfigureParams {
            session: session.to_wire(),
            change: SessionChange::SelectNode {
                node: node.as_str().to_owned(),
            },
        };
        self.client
            .request::<methods::SessionConfigure>(&params)
            .await
            .map_err(refusal)?;
        Ok(())
    }

    /// Rewinds the workspace of the session `preview` is of, undoing the
    /// turns it showed, and says what became of each file and of the
    /// conversation. The files go back where they still hold what the last
    /// turn left, and, when every one did, the conversation returns to
    /// before the first of them ([`RewoundConversation::Moved`]), as
    /// [`Self::select_node`] does. Otherwise, or when that move fails
    /// ([`RewoundConversation::MoveFailed`]), it stays and its clients stay
    /// attached. Either way the session's clients also get a notice saying
    /// what became of each file. Waits for a turn under way to end.
    ///
    /// [`RewoundConversation::Moved`]: rho_protocol::methods::RewoundConversation::Moved
    /// [`RewoundConversation::MoveFailed`]: rho_protocol::methods::RewoundConversation::MoveFailed
    ///
    /// # Errors
    ///
    /// [`TreeError::Moved`] once the conversation moved on since the
    /// preview, as when a turn ended: nothing changed, so preview again.
    /// [`TreeError::Refused`] as for [`Self::rewind_preview`],
    /// [`TreeError::NotLoaded`], [`TreeError::Unserved`] from a rho older
    /// than 3.9, and [`TreeError::Daemon`] otherwise.
    pub async fn rewind_workspace(
        &self,
        preview: &RewindPreview,
    ) -> Result<SessionRewindResponse, TreeError> {
        let params = SessionRewindParams::new(
            preview.session.to_wire(),
            preview.checkpoint.clone(),
            preview.plan.tip.clone(),
        );
        self.client
            .request::<methods::SessionRewind>(&params)
            .await
            .map_err(refusal)
    }
}
