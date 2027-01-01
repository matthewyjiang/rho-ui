//! The session's conversation tree, and the moves along it that a
//! message's actions ask for ([`crate::transcript::moves`]).
//!
//! The view reads the tree (`rho/session/tree`) once the session rests
//! after it may have changed: once attached and caught up, after each
//! turn, and after a move. Each prompt's message on the conversation's
//! current path gets its [`Marks`] from it; a daemon that serves no
//! tree, as one older than rho 3.9, leaves the messages with none.
//! Until the tree is read again, the marks stay drawn but take no
//! clicks: a move worked out from a tree that changed would go
//! somewhere the user didn't mean.
//!
//! Every move but a rewind selects a row (`select_node`): the daemon moves
//! the conversation and detaches its clients, and the view, attached again,
//! replays it from there, keeping what the composer holds. Edit selects the
//! row before the prompt and puts the prompt back in the composer, but for
//! the files attached by path that are gone, which its notice names;
//! Continue selects the prompt's row; the switcher selects the end of the
//! other version's newest branch. Edit and Continue leave a notice above
//! the composer whose Undo selects the row the conversation was at, which
//! nothing on disk depends on, and takes back what Edit put in the
//! composer while its text is as Edit left it. Undoing an edit also puts the
//! transcript back where it was before Edit, once its replay has caught up.
//!
//! A session whose runtime keeps its own conversation, as Claude Code
//! does, has no tree the daemon reads: the view asks for none, and shows
//! why, from the session's engine ([`Capability::Rewind`]).
//!
//! A rewind asks first, in a dialog listing what its preview
//! (`rho/session/rewind/preview`) says it would do ([`super::rewind_dialog`]).
//! Confirmed, it rewinds as previewed (`rho/session/rewind`), and the view
//! says what the daemon answers became of the files and the conversation. A
//! conversation that moved on since the preview, as when another client's
//! turn ended, is previewed and asked about again.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex, ActiveTheme as _, Disableable as _, Icon, IconName, Sizable as _,
};
use gpui_kit::{
    div, AnyElement, App, Context, Hsla, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, Styled as _, Task, Window,
};
use rho_ui_core::{
    Attachment, Capability, Daemon, Entry, Prompt, RewindPreview, RewoundConversation,
    RewoundFileResult, SessionRewindResponse, SessionTree, TreeError, TreeNodeId, TreeRow,
};

use super::rewind_dialog::{self, snippet, Asked};
use super::{turns::RailTree, Loading, SessionView};
use crate::composer::Given;
use crate::design::{space, TOOL};
use crate::transcript::{Marks, Move, MoveKind, TreeRead, Viewport};
use crate::words::{counted, listed};

/// What the view knows of the session's tree, and the read or move under
/// way.
pub(super) struct History {
    tree: Tree,
    /// The tree may have changed since it was read: read it again once the
    /// session rests, and take no move from it meanwhile.
    stale: bool,
    phase: Phase,
    /// Where the transcript goes once the replay the last select set off
    /// has caught up: the select replaced every row it drew.
    land: Option<Viewport>,
    /// Where the user left the view dropped before this one, or was as a
    /// replay replaced its rows, until the session's rows are there
    /// ([`SessionView::take_place`]).
    pub(super) left: Option<Viewport>,
    /// What the last move left to say, above the composer.
    notice: Option<Notice>,
    /// What each prompt's message on the current path can do, by the
    /// message's ID, as the tree last read says ([`marks_of`]).
    marks: Rc<HashMap<String, Marks>>,
}

impl History {
    /// Whether the replay under way ends where the last select asked.
    pub(super) fn lands(&self) -> bool {
        self.land.is_some()
    }

    /// Whether no move is on its way, and none left something to say or
    /// undo.
    pub(super) fn is_settled(&self) -> bool {
        !matches!(self.phase, Phase::Moving) && self.notice.is_none() && self.land.is_none()
    }
}

/// The session's tree, as far as the view knows it.
enum Tree {
    /// Not read yet.
    Unread,
    /// Not read yet: the last read failed, as while another job held the
    /// session, and it is read again at the session's next change.
    Failed,
    Read(Rc<SessionTree>),
    /// The daemon serves no tree, as rho older than 3.9: asked again only
    /// once attached again, as after an upgrade.
    Unserved,
    /// The daemon refuses this session's tree, saying why: asked again only
    /// once attached again.
    Refused(String),
}

impl Tree {
    fn read(&self) -> Option<&SessionTree> {
        match self {
            Self::Read(tree) => Some(tree),
            Self::Unread | Self::Failed | Self::Unserved | Self::Refused(_) => None,
        }
    }
}

/// What the view is waiting on the daemon for.
enum Phase {
    /// Nothing: a stale tree is read once the session rests, and again at
    /// the session's next change if the daemon couldn't read it.
    Idle,
    /// The tree; dropped, which cancels it, once what it would answer with
    /// is stale.
    Reading { _read: Task<()> },
    /// A move, or a rewind's preview.
    Moving,
}

impl Default for History {
    fn default() -> Self {
        Self {
            tree: Tree::Unread,
            stale: true,
            phase: Phase::Idle,
            land: None,
            left: None,
            notice: None,
            marks: Rc::default(),
        }
    }
}

/// What the History surface shows of the session's tree
/// ([`SessionView::history_shown`]): a copy it keeps, so it draws from its
/// own state and only when this changes ([`HistoryShown::same`]).
#[derive(Clone)]
pub(crate) enum HistoryShown {
    /// A subagent's session, whose conversation the view only watches.
    Subagent,
    /// Being read.
    Reading,
    /// Not read yet, and not being read: it is read once the session has
    /// loaded and rests.
    Waiting,
    /// The last read failed; it is read again at the session's next change.
    Failed,
    /// This machine's rho serves no tree.
    Unserved,
    /// The daemon refuses this session's tree, saying why.
    Refused(SharedString),
    Read {
        tree: Rc<SessionTree>,
        /// What each prompt's message on the current path can do, by the
        /// message's ID, as the transcript offers it.
        marks: Rc<HashMap<String, Marks>>,
        moves: Moves,
    },
}

impl HistoryShown {
    /// Whether it shows what `other` does: the same tree and marks as read,
    /// compared by address, as a read makes new ones.
    pub(crate) fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (
                Self::Read { tree, marks, moves },
                Self::Read {
                    tree: other_tree,
                    marks: other_marks,
                    moves: other_moves,
                },
            ) => {
                Rc::ptr_eq(tree, other_tree)
                    && Rc::ptr_eq(marks, other_marks)
                    && moves == other_moves
            }
            (Self::Refused(why), Self::Refused(other)) => why == other,
            (Self::Subagent, Self::Subagent)
            | (Self::Reading, Self::Reading)
            | (Self::Waiting, Self::Waiting)
            | (Self::Failed, Self::Failed)
            | (Self::Unserved, Self::Unserved) => true,
            _ => false,
        }
    }
}

/// Whether a move may go now ([`SessionView::can_move`]): the moves show
/// either way, and take clicks only then.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Moves {
    Go,
    Wait,
}

/// What a move said it did, above the composer.
struct Notice {
    tone: Tone,
    text: String,
    /// What Undo does, for a move that only moved the conversation.
    undo: Option<Undo>,
}

/// Undoing a move: selecting `to`, where the conversation was before it,
/// and for an edit, what else to put back.
struct Undo {
    to: TreeNodeId,
    edit: Option<EditUndo>,
}

/// What undoing an edit puts back besides the conversation.
struct EditUndo {
    /// Where the transcript was before Edit.
    viewport: Viewport,
    /// What Edit put in the composer.
    given: Given,
}

#[derive(Clone, Copy)]
enum Tone {
    /// The conversation continues from another point.
    Moved,
    /// Files were put back.
    Rewound,
    /// Some files stayed, so the conversation did too.
    Kept,
}

/// A move the tree resolved, to send.
enum Resolved {
    /// Select `node`, then do what `then` says.
    Select { node: TreeNodeId, then: Then },
    /// Preview a rewind of `checkpoint`, then ask as `asked` says.
    Rewind {
        checkpoint: TreeNodeId,
        asked: Asked,
    },
}

/// What a select does once the daemon answers it.
enum Then {
    /// Put `back` in the composer, and say the conversation continues
    /// from before it, offering to undo back to `undo`.
    Edit {
        back: Back,
        undo: TreeNodeId,
        viewport: Viewport,
    },
    /// Say the conversation continues from the reply to `prompt`, offering
    /// to undo back to `undo`.
    Continue { prompt: String, undo: TreeNodeId },
    /// Say the conversation continues on another branch, offering to undo
    /// back to `undo`.
    Branch { undo: TreeNodeId },
    /// Nothing more: another version shows, which its switcher goes back
    /// from.
    Version,
    /// Take what an edit gave back out of the composer, while its text is
    /// unchanged.
    Undo { given: Option<Given> },
}

/// A message on its way back to the composer.
struct Back {
    prompt: Prompt,
    /// The names of the files it comes back without.
    gone: Vec<SharedString>,
}

impl Back {
    /// `prompt` without the files attached by path that the session's
    /// machine no longer has. When the machine can't say, all stay.
    async fn without_gone(daemon: &Daemon, prompt: Prompt) -> Self {
        let paths: Vec<String> = prompt.attachments().iter().filter_map(sent_path).collect();
        let there = match daemon.host() {
            Some(host) if !paths.is_empty() => host.is_file(&paths).await.unwrap_or_default(),
            _ => Vec::new(),
        };
        let mut there = there.into_iter();
        let mut gone = Vec::new();
        let about = rho_ui_core::chat::quote(prompt.about()).cloned();
        let (text, mut attachments) = prompt.into_parts();
        attachments.retain(|attachment| {
            if sent_path(attachment).is_none() || there.next().unwrap_or(true) {
                return true;
            }
            if let Attachment::File(file) = attachment {
                gone.push(crate::attachments::file_label(file));
            }
            false
        });
        Self {
            prompt: match about {
                Some(about) => Prompt::new(text, attachments).with_about(about),
                None => Prompt::new(text, attachments),
            },
            gone,
        }
    }

    /// Says the conversation continues from before the message, and which
    /// files it comes back without.
    fn notice(&self) -> String {
        let continuing = format!("Continuing from before “{}”.", snippet(self.prompt.text()));
        let (are, they) = match self.gone.len() {
            0 => return continuing,
            1 => ("is", "it isn’t"),
            _ => ("are", "they aren’t"),
        };
        let gone = listed(&self.gone);
        format!("{continuing} {gone} {are} gone, so {they} attached.")
    }
}

/// The path the agent reads `attachment` at, for a file sent by its path.
fn sent_path(attachment: &Attachment) -> Option<String> {
    match attachment {
        Attachment::File(file) if file.text().is_none() => {
            Some(file.path()?.to_string_lossy().into_owned())
        }
        _ => None,
    }
}

/// What each prompt's message on the conversation's current path can do
/// along `tree`, by the message's ID, with the session's `entries` saying
/// who wrote it.
fn marks_of(tree: &SessionTree, entries: &[Entry]) -> HashMap<String, Marks> {
    let not_persons: HashSet<&str> = entries
        .iter()
        .filter_map(|entry| match entry {
            Entry::User(message) if message.origin().is_some() => Some(message.id()),
            _ => None,
        })
        .collect();
    let turns: Vec<TreeRow<'_>> = tree
        .rows()
        .filter(TreeRow::on_current_path)
        .filter(TreeRow::is_turn)
        .collect();
    // The current path, oldest first, runs deeper with each row.
    let last_depth = turns.iter().map(TreeRow::depth).max();
    turns
        .iter()
        .filter_map(|row| {
            let prompt = row.prompt()?;
            let marks = Marks {
                version: row
                    .versions()
                    .filter(|versions| versions.rows.len() > 1)
                    .map(|versions| (versions.at, versions.rows.len())),
                rewinds: !row.checkpoints().is_empty(),
                // A later turn to drop; a compaction after the last one is
                // no reason to offer it.
                continues: Some(row.depth()) != last_depth,
                edits: !matches!(
                    prompt.source,
                    Some(
                        rho_ui_core::TreePromptSource::Agent
                            | rho_ui_core::TreePromptSource::Automatic
                    )
                ) && !not_persons.contains(prompt.message.as_str()),
            };
            Some((prompt.message.as_str().to_owned(), marks))
        })
        .collect()
}

impl SessionView {
    /// Whether the session rests: caught up, and no turn runs.
    fn rests(&self) -> bool {
        matches!(self.loading, Loading::Ready) && !self.session.is_replaying() && !self.is_busy()
    }

    /// Whether a move may go now: the tree is as the daemon has it, nothing
    /// else is under way, and the session rests.
    fn can_move(&self) -> bool {
        self.tree_moves() && self.rests()
    }

    /// Whether the tree as read takes moves, once the session rests.
    fn tree_moves(&self) -> bool {
        !self.history.stale && matches!(self.history.phase, Phase::Idle)
    }

    fn moves(&self) -> Moves {
        if self.can_move() {
            Moves::Go
        } else {
            Moves::Wait
        }
    }

    /// What the History surface shows of the session's tree. It asks again
    /// each time the view changes.
    pub(crate) fn history_shown(&self) -> HistoryShown {
        if self.is_subagent() {
            return HistoryShown::Subagent;
        }
        if !self.holds() {
            return HistoryShown::Refused(
                "Select this session in the sidebar to see its history.".into(),
            );
        }
        match &self.history.tree {
            Tree::Unread | Tree::Failed if matches!(self.history.phase, Phase::Reading { .. }) => {
                HistoryShown::Reading
            }
            Tree::Unread => HistoryShown::Waiting,
            Tree::Failed => HistoryShown::Failed,
            Tree::Unserved => HistoryShown::Unserved,
            Tree::Refused(why) => HistoryShown::Refused(why.clone().into()),
            Tree::Read(tree) => HistoryShown::Read {
                tree: Rc::clone(tree),
                marks: Rc::clone(&self.history.marks),
                moves: self.moves(),
            },
        }
    }

    /// Whether the view reads the session's tree at all. A bot's chats go on
    /// for months and are never moved back, so theirs isn't, nor is one that
    /// may yet turn out to be one of those.
    pub(super) fn has_tree(&self) -> bool {
        !self.is_subagent() && !self.bot.unsaid && self.bot_session().is_none()
    }

    /// Lets go of a tree read before the session was known as a bot's.
    pub(super) fn forget_tree(&mut self, cx: &mut Context<'_, Self>) {
        if self.has_tree() {
            return;
        }
        self.rail = RailTree::default();
        self.history.tree = Tree::Unread;
        self.history.phase = Phase::Idle;
        self.history.stale = true;
        self.show_marks(cx);
    }

    /// A turn began: what the last move said is behind it, and no move may
    /// go until it ends.
    pub(super) fn history_turn_began(&mut self) {
        self.history.notice = None;
    }

    /// The tree may have changed: its moves take no clicks until it is read
    /// again, once the session rests.
    pub(super) fn history_stale(&mut self, cx: &mut Context<'_, Self>) {
        self.history.stale = true;
        // One that holds it reads it below at rest, for the rail too.
        if !self.holds() {
            self.rail.ask_again();
        }
        if matches!(self.history.phase, Phase::Reading { .. }) {
            self.history.phase = Phase::Idle;
        }
        self.show_marks(cx);
    }

    /// The view attached to the session again, perhaps to a daemon that
    /// now serves its tree.
    pub(super) fn history_attached(&mut self, cx: &mut Context<'_, Self>) {
        if matches!(self.history.tree, Tree::Unserved | Tree::Refused(_)) {
            self.history.tree = Tree::Unread;
        }
        self.rail.ask_again();
        self.history_stale(cx);
    }

    /// Reads the session's tree if it may have changed and the session
    /// rests, for the messages' moves.
    pub(super) fn read_history(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if let Some(why) = self.session.engine().unavailable(Capability::Rewind) {
            if !matches!(&self.history.tree, Tree::Refused(was) if was == why) {
                self.history.stale = false;
                self.history.tree = Tree::Refused(why.to_owned());
                self.show_marks(cx);
            }
            return;
        }
        let idle = matches!(self.history.phase, Phase::Idle);
        let unserved = matches!(self.history.tree, Tree::Unserved | Tree::Refused(_));
        if !self.has_tree() || unserved {
            return;
        }
        if !self.history.stale || !idle || !self.rests() {
            return;
        }
        let (daemon, id) = (self.daemon.clone(), self.session.id().clone());
        let read = cx.spawn_in(window, async move |this, cx| {
            let tree = daemon.session_tree(&id).await;
            let _ = this.update(cx, |this, cx| {
                let history = &mut this.history;
                history.phase = Phase::Idle;
                match tree {
                    Ok(tree) => {
                        let tree = Rc::new(tree);
                        history.stale = false;
                        history.tree = Tree::Read(Rc::clone(&tree));
                        this.rail.read(tree);
                    }
                    Err(TreeError::Unserved) => {
                        history.stale = false;
                        history.tree = Tree::Unserved;
                    }
                    Err(TreeError::Refused(why)) => {
                        history.stale = false;
                        history.tree = Tree::Refused(why);
                    }
                    // Busy, as while another job holds the session, not
                    // loaded, or the connection went: it stays stale, and is
                    // read again at the session's next change. A tree read
                    // before still shows meanwhile.
                    Err(_) => {
                        if matches!(history.tree, Tree::Unread) {
                            history.tree = Tree::Failed;
                        }
                    }
                }
                this.show_marks(cx);
                cx.notify();
            });
        });
        self.history.phase = Phase::Reading { _read: read };
        cx.notify();
    }

    /// Gives the transcript the moves the tree offers, taking clicks only
    /// while a move may go: again when its messages change, as when an
    /// older page brings some in.
    pub(super) fn show_marks(&mut self, cx: &mut Context<'_, Self>) {
        let entries = self.loading.drawn(&self.session).unwrap_or_default();
        let marks = (self.history.tree.read()).map_or_default(|tree| marks_of(tree, entries));
        self.history.marks = Rc::new(marks.clone());
        let read = if self.tree_moves() {
            TreeRead::Current
        } else {
            TreeRead::Stale
        };
        self.transcript.set_marks(marks, read, entries, cx);
        // Only the engine refuses every move ahead of a read.
        self.transcript
            .set_refused(self.unavailable(Capability::Rewind));
        // What the History surface shows changed too.
        cx.notify();
    }

    /// Carries out the move a message's action asked for, from the
    /// transcript or the History surface.
    pub(crate) fn take_move(
        &mut self,
        action: &Move,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if !self.can_move() {
            return;
        }
        let resolved = self.resolve(action, cx);
        if resolved.is_some() && action.kind == MoveKind::Edit {
            self.focus_composer(window, cx);
        }
        match resolved {
            Some(Resolved::Select { node, then }) => self.select(node, then, None, window, cx),
            Some(Resolved::Rewind { checkpoint, asked }) => {
                self.preview_rewind(checkpoint, asked, window, cx);
            }
            None => {}
        }
    }

    /// What `action` selects or rewinds, by the tree as last read; `None`
    /// for a prompt it no longer has on the conversation's current path,
    /// or an Edit of one the person didn't write.
    fn resolve(&self, action: &Move, cx: &App) -> Option<Resolved> {
        let tree = self.history.tree.read()?;
        let current = tree.current()?.id().clone();
        let row = tree
            .row_of_message(&action.prompt)
            .filter(TreeRow::on_current_path)?;
        // The tree keeps only the start of a long prompt.
        let entries = self.loading.drawn(&self.session)?;
        let message = entries.iter().find_map(|entry| match entry {
            Entry::User(message) if message.id() == action.prompt.as_ref() => Some(message),
            _ => None,
        })?;
        let whole = || Prompt::new(message.words().to_owned(), message.attachments().to_vec());
        let (node, then) = match action.kind {
            // Its text would go out as the person's own.
            MoveKind::Edit if message.origin().is_some() => return None,
            MoveKind::Edit => {
                let undo = current;
                let viewport = self.transcript.viewport(entries, cx);
                (
                    row.parent()?.id().clone(),
                    Then::Edit {
                        back: Back {
                            prompt: whole(),
                            gone: Vec::new(),
                        },
                        undo,
                        viewport,
                    },
                )
            }
            MoveKind::Continue => {
                // The last row before the next prompt's: a turn that
                // compacted part way ends on the compaction's row, after
                // its own.
                let next = tree
                    .rows()
                    .filter(TreeRow::on_current_path)
                    .filter(TreeRow::is_turn)
                    .find(|next| next.depth() > row.depth())?;
                let then = Then::Continue {
                    prompt: message.words().to_owned(),
                    undo: current,
                };
                (next.parent()?.id().clone(), then)
            }
            MoveKind::Older | MoveKind::Newer => {
                let versions = row.versions()?;
                let to = match action.kind {
                    MoveKind::Newer => versions.at + 1,
                    _ => versions.at.checked_sub(1)?,
                };
                (versions.rows.get(to)?.tip().id().clone(), Then::Version)
            }
            MoveKind::Rewind => {
                let checkpoint = row.checkpoints().first()?.id.clone();
                let asked = Asked {
                    prompt: whole(),
                    before: row.parent()?.id().clone(),
                    moved: false,
                };
                return Some(Resolved::Rewind { checkpoint, asked });
            }
        };
        Some(Resolved::Select { node, then })
    }

    /// Continues the conversation on the branch of `row`, a row off the
    /// current path, from the end of its newest branch, as the History
    /// surface asks.
    pub(crate) fn switch_branch(
        &mut self,
        row: &TreeNodeId,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if !self.can_move() {
            return;
        }
        let Some(tree) = self.history.tree.read() else {
            return;
        };
        let (Some(row), Some(current)) = (tree.row(row), tree.current()) else {
            return;
        };
        if row.on_current_path() {
            return;
        }
        let (node, undo) = (row.tip().id().clone(), current.id().clone());
        self.select(node, Then::Branch { undo }, None, window, cx);
    }

    /// Reveal an already loaded prompt immediately. Only seek through
    /// older pages when the prompt is outside the loaded transcript.
    pub(crate) fn reveal_message(
        &mut self,
        message: &str,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(entries) = self.loading.drawn(&self.session) else {
            return;
        };
        if let Some(at) = entries
            .iter()
            .position(|entry| matches!(entry, Entry::User(user) if user.id() == message))
        {
            self.transcript.scroll_to_entry(at, cx);
        } else if self.session.earlier().is_some() {
            self.go_to_turn(SharedString::from(message.to_owned()), window, cx);
        }
    }

    /// A move is on its way: the messages' moves take no clicks meanwhile.
    fn begin_move(&mut self, cx: &mut Context<'_, Self>) {
        self.history.phase = Phase::Moving;
        self.history.notice = None;
        self.transcript.call_off_jump();
        self.show_marks(cx);
        cx.notify();
    }

    /// The move came back, and may have changed the tree.
    fn end_move(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.history.phase = Phase::Idle;
        self.history_stale(cx);
        self.read_history(window, cx);
        cx.notify();
    }

    /// A rewind's preview came back, which changed nothing.
    fn end_preview(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.history.phase = Phase::Idle;
        self.show_marks(cx);
        self.read_history(window, cx);
        cx.notify();
    }

    /// Continues the conversation from `node`, then does what `then` says,
    /// and puts the transcript at `land` once its replay has caught up.
    fn select(
        &mut self,
        node: TreeNodeId,
        mut then: Then,
        land: Option<Viewport>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.begin_move(cx);
        // Set before the request goes: its replay may come before its reply.
        self.history.land = land;
        let (daemon, id) = (self.daemon.clone(), self.session.id().clone());
        cx.spawn_in(window, async move |this, cx| {
            // First, so the message comes back as the conversation moves.
            if let Then::Edit { back, .. } = &mut then {
                *back = Back::without_gone(&daemon, std::mem::take(&mut back.prompt)).await;
            }
            let selected = daemon.select_node(&id, &node).await;
            let _ = this.update_in(cx, |this, window, cx| {
                match selected {
                    Ok(()) => this.selected(then, window, cx),
                    Err(error) => {
                        this.history.land = None;
                        this.error = Some(format!("Couldn't continue from there: {error}"));
                    }
                }
                this.end_move(window, cx);
            });
        })
        .detach();
    }

    /// The conversation continues from the selected row: does what `then`
    /// says.
    fn selected(&mut self, then: Then, window: &mut Window, cx: &mut Context<'_, Self>) {
        let (text, undo) = match then {
            Then::Edit {
                back,
                undo,
                viewport,
            } => {
                let text = back.notice();
                let given = (self.composer).update(cx, |composer, cx| {
                    composer.give_back(back.prompt, window, cx)
                });
                (
                    text,
                    Undo {
                        to: undo,
                        edit: Some(EditUndo { viewport, given }),
                    },
                )
            }
            Then::Continue { prompt, undo } => (
                format!("Continuing from the reply to “{}”.", snippet(&prompt)),
                Undo {
                    to: undo,
                    edit: None,
                },
            ),
            Then::Branch { undo } => (
                "Switched branch.".to_owned(),
                Undo {
                    to: undo,
                    edit: None,
                },
            ),
            Then::Undo { given } => {
                if let Some(given) = given {
                    (self.composer)
                        .update(cx, |composer, cx| composer.withdraw(&given, window, cx));
                }
                return;
            }
            Then::Version => return,
        };
        self.history.notice = Some(Notice {
            tone: Tone::Moved,
            text,
            undo: Some(undo),
        });
    }

    /// Escape from the composer or History leaves a rewritten prompt alone.
    pub(crate) fn cancel_edit(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> bool {
        let untouched = self
            .history
            .notice
            .as_ref()
            .and_then(|notice| notice.undo.as_ref()?.edit.as_ref())
            .is_some_and(|edit| self.composer.read(cx).is_untouched(&edit.given, cx));
        if !untouched || self.is_busy() {
            return false;
        }
        self.undo_history(window, cx);
        true
    }

    /// Undoes the last move, from its notice's Undo or from Escape.
    pub(super) fn undo_history(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if !self.can_move() {
            return;
        }
        let Some(Undo { to, edit }) = self
            .history
            .notice
            .as_mut()
            .and_then(|notice| notice.undo.take())
        else {
            return;
        };
        let (given, land) = edit.map(|edit| (edit.given, edit.viewport)).unzip();
        self.select(to, Then::Undo { given }, land, window, cx);
    }

    /// Puts the transcript where the last select asked, once its replay has
    /// caught up and the rows are drawn again.
    pub(super) fn land_history(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if let Some(viewport) = self.history.land.take() {
            self.land_at(viewport, window, cx);
        }
    }

    /// Puts the transcript at `viewport`, once its row is loaded.
    pub(super) fn land_at(
        &mut self,
        viewport: Viewport,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if let Some(viewport) = self.seek_landing(viewport, window, cx) {
            self.transcript
                .restore_viewport(viewport, self.session.entries(), cx);
        }
    }

    /// Asks the daemon what rewinding `checkpoint` would do, then asks the
    /// user in a dialog, as `asked`.
    fn preview_rewind(
        &mut self,
        checkpoint: TreeNodeId,
        asked: Asked,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.begin_move(cx);
        let (daemon, id) = (self.daemon.clone(), self.session.id().clone());
        let view = cx.entity().downgrade();
        cx.spawn_in(window, async move |this, cx| {
            let preview = daemon.rewind_preview(&id, &checkpoint).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.end_preview(window, cx);
                match preview {
                    Ok(preview) => {
                        let cwd = this.cwd.path.clone();
                        rewind_dialog::open(preview, asked, cwd, view, window, cx);
                    }
                    Err(error) => this.error = Some(format!("Couldn't plan the rewind: {error}")),
                }
            });
        })
        .detach();
    }

    /// Rewinds as `preview` showed, once the user confirmed what `asked`
    /// asked.
    pub(super) fn rewind(
        &mut self,
        preview: RewindPreview,
        asked: Asked,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        // The daemon holds the rewind to the preview's tip, so a tree read
        // under way need not end first.
        if matches!(self.history.phase, Phase::Moving) {
            return;
        }
        self.begin_move(cx);
        let daemon = self.daemon.clone();
        cx.spawn_in(window, async move |this, cx| {
            let answer = match daemon.rewind_workspace(&preview).await {
                // Looked for once the files are back as they were.
                Ok(answer) => {
                    let back = Back::without_gone(&daemon, asked.prompt.clone()).await;
                    Ok((answer, back))
                }
                Err(error) => Err(error),
            };
            let _ = this.update_in(cx, |this, window, cx| {
                match answer {
                    Ok((answer, back)) => {
                        this.end_move(window, cx);
                        this.rewound(&answer, &asked.before, back, window, cx);
                    }
                    // Nothing changed but the conversation, elsewhere: ask
                    // again, as it now stands.
                    Err(TreeError::Moved) => {
                        this.end_move(window, cx);
                        let checkpoint = preview.checkpoint().clone();
                        let asked = Asked {
                            moved: true,
                            ..asked
                        };
                        this.preview_rewind(checkpoint, asked, window, cx);
                    }
                    Err(error) => {
                        this.end_move(window, cx);
                        this.error = Some(format!("Couldn't rewind: {error}"));
                    }
                }
            });
        })
        .detach();
    }

    /// Says what the daemon answers a rewind did, and puts `back` in the
    /// composer when the conversation went back to `before` it.
    fn rewound(
        &mut self,
        answer: &SessionRewindResponse,
        before: &TreeNodeId,
        back: Back,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let written = answer
            .files
            .iter()
            .filter(|file| matches!(file.result, RewoundFileResult::Written))
            .count();
        let put_back = format!("Put back {}.", counted(written, "file"));
        let (tone, text) = match &answer.conversation {
            RewoundConversation::Moved { to } if to == before => {
                let text = format!("{put_back} {}", back.notice());
                self.give_back(back.prompt, window, cx);
                (Tone::Rewound, text)
            }
            // Part way along the prompt's row: its turn took no checkpoint,
            // and a later turn of the row did.
            RewoundConversation::Moved { .. } => (
                Tone::Rewound,
                format!("{put_back} Continuing from the first checkpoint after it."),
            ),
            RewoundConversation::Stayed => (
                Tone::Kept,
                format!(
                    "Put back {written} of {}. Not every file could go back, so the conversation \
                     stays where it was.",
                    counted(answer.files.len(), "file")
                ),
            ),
            RewoundConversation::MoveFailed { error } => {
                self.error = Some(format!(
                    "{put_back} The conversation couldn't go back to before the message: {error}"
                ));
                return;
            }
            // A newer daemon's outcome: the files are all it can say.
            _ => (Tone::Rewound, put_back),
        };
        self.history.notice = Some(Notice {
            tone,
            text,
            undo: None,
        });
        cx.notify();
    }

    /// What the last move said it did, above the composer. Not Kit's
    /// `Alert`, which has no place for an action such as Undo.
    pub(super) fn render_history_notice(&self, cx: &mut Context<'_, Self>) -> Option<AnyElement> {
        let notice = self.history.notice.as_ref()?;
        let theme = cx.theme();
        let (icon, color): (Lucide, Hsla) = match notice.tone {
            Tone::Moved => (Lucide::GitFork, theme.info),
            Tone::Rewound => (Lucide::Undo2, theme.success),
            Tone::Kept => (Lucide::TriangleAlert, theme.warning),
        };
        let (radius, border) = (theme.radius, theme.border);
        let undo = notice.undo.as_ref().map(|_| {
            Button::new("history-undo")
                .ghost()
                .with_size(TOOL)
                .label("Undo")
                // Until the tree is read again after the move.
                .disabled(!self.can_move())
                .on_click(cx.listener(|this, _, window, cx| this.undo_history(window, cx)))
        });
        let close = Button::new("history-notice-close")
            .ghost()
            .xsmall()
            .icon(IconName::Close)
            .accessibility_label("Close")
            .tooltip("Close")
            .on_click(cx.listener(|this, _, _, cx| {
                this.history.notice = None;
                cx.notify();
            }));
        Some(
            h_flex()
                .id("history-notice")
                .test_support()
                .w_full()
                .gap(space::SIBLING)
                .px_3()
                .py(space::PART)
                .rounded(radius)
                .border_1()
                .border_color(border)
                .text_sm()
                .child(Icon::new(icon).small().flex_shrink_0().text_color(color))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(SharedString::from(notice.text.clone())),
                )
                .children(undo)
                .child(close)
                .into_any_element(),
        )
    }
}
