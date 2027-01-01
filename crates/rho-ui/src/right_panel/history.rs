//! The History surface: the session's conversation tree as an outline
//! ([`SessionTree::outline`]), the current path down the left and each
//! branch it left after the row it split from, one further in. A row says
//! what its turn changed, the file changes its checkpoints hold and the
//! tools a rewind can't undo, and when.
//!
//! Clicking a row opens it, and one on the current path also scrolls the
//! transcript to its prompt. An open row offers the moves of its prompt's
//! message in the transcript ([`crate::transcript::moves`]): Continue from
//! here, Edit and resend if the person wrote it, and Rewind; a row off the current path offers to
//! switch to its branch, from the end of the branch's newest turn. The
//! session's view reads the tree and carries out the moves; this surface
//! keeps a copy of what the view shows of it
//! ([`SessionView::history_shown`]), taken each time the view changes, and
//! draws from it the rows on screen.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    list::ListItem,
    scroll::ScrollableElement as _,
    spinner::Spinner,
    tag::Tag,
    v_flex, ActiveTheme as _, Disableable as _, Icon, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, list, rems, AnyElement, App, Context, Entity, FocusHandle, InteractiveElement as _,
    IntoElement, KeyDownEvent, ListAlignment, ListState, ParentElement as _, Pixels, Render,
    SharedString, Styled, Subscription, WeakEntity, Window,
};
use std::rc::Rc;

use rho_ui_core::{
    HandoffMove, SessionTree, TreeNodeId, TreeRow, TreeRowContent, UntrackedEffectKind,
};

use super::{message, message_with_action};
use crate::design::{space, Pill as _, TOOL};
use crate::previews;
use crate::session_view::{HistoryShown, Moves, SessionView};
use crate::sidebar::SidebarView;
use crate::time::{now_unix, relative_age};
use crate::transcript::{Label, Marks, ModelLabels, Move, MoveKind};
use crate::updates::UpdateRho;
use crate::words::counted;

/// How far in each branch of the outline goes, about as far as the dot is
/// wide and its gap.
const INDENT_REMS: f32 = 0.875;
/// How many branches in the outline goes at most: at the panel's narrowest
/// (`MIN_WIDTH_REMS`, 16), a row's title and its age have 13.4 rems past
/// the padding (1.5), the dot and its gap (1.1); 4 branches take 3.5 of
/// them and leave 9.9. Deeper branches line up with the fourth.
const MAX_INDENT: u16 = 4;
/// The dot's column, which an open row's moves start after.
const DOT_REMS: f32 = 0.625;

pub(super) struct HistorySurface {
    /// The session's view, which keeps the tree and makes the moves.
    view: WeakEntity<SessionView>,
    /// What the view showed of the tree when it last changed; `None` when
    /// there was no view to follow. A tree read afresh builds the outline again
    /// ([`Self::lines`]); a streamed reply builds nothing.
    history: Option<HistoryShown>,
    /// Takes [`Self::history`] again each time the view changes.
    _watch: Option<Subscription>,
    sidebar: Entity<SidebarView>,
    /// Draws the rows' ages again as the sidebar does its own.
    _ages: Subscription,
    /// The outline of the tree [`Self::history`] read, as the list draws
    /// it: built once for each tree, not for each frame.
    lines: Rc<[Line]>,
    /// What the outline holds, "4 turns · 1 branch", counted with it.
    summary: SharedString,
    /// The outline's scroll and its rows' heights. Only the rows on screen
    /// are built: the panel draws on every change of the session's view,
    /// each streamed reply's included, and with rho's longest tree, of 879
    /// rows, a frame took 52 ms building them all, 3 ms building those on
    /// screen and 2 ms with the tab empty (debug build).
    list: ListState,
    focus: FocusHandle,
    /// The row opened to show its moves, by ID, so a read keeps it open.
    open: Option<TreeNodeId>,
}

/// One row of the outline ([`SessionTree::outline`]), owned, for a tree the
/// surface keeps.
struct Line {
    id: TreeNodeId,
    /// How many branches in from the current path's line it is.
    indent: usize,
    /// Whether a branch starts at it.
    branches: bool,
}

impl HistorySurface {
    pub(super) fn new(
        view: &WeakEntity<SessionView>,
        sidebar: &Entity<SidebarView>,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        let watched = view.upgrade();
        let mut this = Self {
            view: view.clone(),
            history: None,
            _watch: watched.as_ref().map(|view| {
                cx.observe(view, |this, view, cx| {
                    let shown = view.read(cx).history_shown();
                    if !this.history.as_ref().is_some_and(|was| was.same(&shown)) {
                        this.show(shown);
                        cx.notify();
                    }
                })
            }),
            sidebar: sidebar.clone(),
            _ages: cx.observe(sidebar, |_, _, cx| cx.notify()),
            lines: Rc::from([]),
            summary: SharedString::default(),
            // A closed prompt measured 30.5 px at the default scale. Give
            // unseen rows that space until GPUI replaces it with their real
            // heights, or the scrollbar ends at the last measured row.
            list: ListState::new(0, ListAlignment::Top, Pixels::ZERO)
                .with_uniform_item_height(cx.theme().font_size * 2.),
            focus: cx.focus_handle().tab_stop(true),
            open: None,
        };
        if let Some(view) = watched {
            this.show(view.read(cx).history_shown());
        }
        this
    }

    /// Shows `shown`, building the outline again for a tree read afresh.
    fn show(&mut self, shown: HistoryShown) {
        let tree = |history: Option<&HistoryShown>| match history {
            Some(HistoryShown::Read { tree, .. }) => Some(Rc::clone(tree)),
            _ => None,
        };
        let same_tree = match (tree(self.history.as_ref()), tree(Some(&shown))) {
            (Some(was), Some(now)) => Rc::ptr_eq(&was, &now),
            _ => false,
        };
        if same_tree {
            // What an open row offers may have changed, and its height too.
            self.remeasure_open();
        } else {
            // The row at the top stays there, wherever the new outline lists
            // it: a move reorders the outline.
            let mut top = self.list.logical_scroll_top();
            let at_top = top
                .item_ix
                .checked_sub(1)
                .and_then(|at| self.lines.get(at))
                .map(|line| line.id.clone());
            let new = tree(Some(&shown));
            self.lines = new.as_deref().map_or_else(|| Rc::from([]), lines);
            self.summary = new
                .as_deref()
                .map_or_default(|tree| summary(tree, &self.lines));
            if let Some(at) = at_top.and_then(|id| self.lines.iter().position(|line| line.id == id))
            {
                top.item_ix = at + 1;
            }
            // The summary, then the rows.
            self.list.reset(self.lines.len() + 1);
            self.list.scroll_to(top);
        }
        self.history = Some(shown);
    }

    /// Has the list measure the open row again, as its height changes.
    fn remeasure_open(&self) {
        let at = self
            .open
            .as_ref()
            .and_then(|open| self.lines.iter().position(|line| &line.id == open));
        if let Some(at) = at {
            self.list.remeasure_items(at + 1..at + 2);
        }
    }

    /// Follows `view`, the session's view now: one made again for the
    /// session takes the last one's place.
    pub(super) fn follow(&mut self, view: &WeakEntity<SessionView>, cx: &mut Context<'_, Self>) {
        if self.view.entity_id() != view.entity_id() {
            *self = Self::new(view, &self.sidebar.clone(), cx);
            cx.notify();
        }
    }

    /// Opens row `id`, or closes it if it was open; a row on the current
    /// path also scrolls the transcript to its prompt, `message`.
    fn toggle(
        &mut self,
        id: &TreeNodeId,
        message: Option<&str>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        window.focus(&self.focus, cx);
        self.remeasure_open();
        if self.open.as_ref() == Some(id) {
            self.open = None;
        } else {
            self.open = Some(id.clone());
            self.remeasure_open();
            if let (Some(message), Some(view)) = (message, self.view.upgrade()) {
                view.update(cx, |view, cx| view.reveal_message(message, cx));
            }
        }
        cx.notify();
    }
}

impl Render for HistorySurface {
    fn render(&mut self, _: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let Some(history) = &self.history else {
            return empty(message("No session open", None));
        };
        let icon = || Some(Icon::new(Lucide::ListTree).into_any_element());
        match history {
            HistoryShown::Subagent => empty(message("Subagents have no history.", icon())),
            HistoryShown::Reading => empty(message(
                "Reading the session's history…",
                Some(Spinner::new().into_any_element()),
            )),
            HistoryShown::Waiting => empty(message("Waiting for turn to end…", icon())),
            HistoryShown::Failed => empty(message("Couldn't read history.", icon())),
            HistoryShown::Unserved => {
                let update = self.view.upgrade().map(|view| {
                    let machine = view.read(cx).key().machine;
                    UpdateRho::new("history", &machine).into_any_element()
                });
                empty(message_with_action(
                    "Rho on the session's machine is too old for a session's history. Update Rho to 3.9 or \
                     newer.",
                    icon(),
                    update,
                ))
            }
            HistoryShown::Refused(why) => empty(message(
                format!("Rho can't show this session's history: {why}"),
                icon(),
            )),
            HistoryShown::Read { .. } => self.render_tree(cx),
        }
    }
}

impl HistorySurface {
    /// The outline [`Self::lines`] holds. GPUI's `list` builds only the
    /// rows on screen and measures each, as an open row's height is its
    /// prompt's and its moves'; Kit's lists can't: `List` is a picker
    /// driven by a delegate, and `v_virtual_list` takes every row's height
    /// up front.
    fn render_tree(&self, cx: &Context<'_, Self>) -> AnyElement {
        if self.lines.is_empty() {
            return empty(message(
                "No history yet",
                Some(Icon::new(Lucide::ListTree).into_any_element()),
            ));
        }
        let summary = self.summary.clone();
        let render = cx.processor(move |this: &mut Self, at: usize, _: &mut Window, cx| {
            match at.checked_sub(1) {
                None => div()
                    .id("history-summary")
                    .test_support()
                    .px_3()
                    .pt_2()
                    .pb_2()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(summary.clone())
                    .into_any_element(),
                Some(at) => this.render_line(at, cx),
            }
        });
        div()
            .id("history-page")
            .test_support()
            .relative()
            .size_full()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::scroll_key))
            .child(list(self.list.clone(), render).size_full())
            .vertical_scrollbar(&self.list)
            .into_any_element()
    }

    fn scroll_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        use crate::scroll_keys::ScrollKey;
        if event.keystroke.modifiers.modified() {
            return;
        }
        let height = self.list.viewport_bounds().size.height;
        match event.keystroke.key.as_str() {
            "escape" => {
                let cancelled = self
                    .view
                    .update(cx, |view, cx| view.cancel_edit(window, cx));
                if !matches!(cancelled, Ok(true)) {
                    return;
                }
            }
            "home" => self.list.scroll_to(gpui_kit::ListOffset::default()),
            "end" => self.list.scroll_to_end(),
            "pageup" => self
                .list
                .scroll_by(ScrollKey::PageUp.distance(height, window)),
            "pagedown" => self
                .list
                .scroll_by(ScrollKey::PageDown.distance(height, window)),
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// Line `at` of the outline, as the tree [`Self::history`] read has it.
    fn render_line(&self, at: usize, cx: &Context<'_, Self>) -> AnyElement {
        let (Some(line), Some(HistoryShown::Read { tree, marks, moves })) =
            (self.lines.get(at), self.history.as_ref())
        else {
            return div().into_any_element();
        };
        let Some(row) = tree.row(&line.id) else {
            return div().into_any_element();
        };
        // A prompt's moves, as its message offers them, on the current
        // path alone.
        let offered = row
            .prompt()
            .filter(|_| row.on_current_path())
            .and_then(|prompt| marks.get(prompt.message.as_str()).copied());
        let shown = Shown {
            offered,
            current: tree.current() == Some(row),
            moves: *moves,
            now: now_unix(),
        };
        self.render_row(row, line.indent, shown, cx)
    }

    /// Row `row`, `indent` branches in, open if it is [`Self::open`], as
    /// `shown` says.
    fn render_row(
        &self,
        row: TreeRow<'_>,
        indent: usize,
        shown: Shown,
        cx: &Context<'_, Self>,
    ) -> AnyElement {
        let Shown { current, now, .. } = shown;
        let id = row.id().clone();
        let open = self.open.as_ref() == Some(&id);
        let theme = cx.theme();
        let on_path = row.on_current_path();
        let message = row
            .prompt()
            .filter(|_| on_path)
            .map(|prompt| prompt.message.as_str().to_owned());
        let title = if let Some((moves, _)) = row.handoff() {
            let label = self.handoff_label(&moves, cx);
            if open {
                label.wrapped()
            } else {
                label.line()
            }
        } else {
            let whole = if open { whole(row) } else { None };
            whole.unwrap_or_else(|| title(row)).into_any_element()
        };
        let age = row
            .wire()
            .saved_at
            .and_then(|millis| i64::try_from(millis / 1000).ok())
            .map(|at| relative_age(now - at));
        let marker = if current {
            Tag::secondary()
                .pill(theme)
                .flex_none()
                .child("Current")
                .into_any_element()
        } else {
            div()
                .flex_none()
                .text_xs()
                .text_color(theme.muted_foreground)
                .children(age)
                .into_any_element()
        };
        let detail = changes(row);
        let ids = SharedString::from(format!("history-row-{}", id.as_str()));
        let surface = cx.entity().downgrade();
        let actions = open.then(|| self.render_actions(row, shown, indent));
        let item = ListItem::new(ids)
            // Its padding, which an open row's moves line up with.
            .px_3()
            .selected(open)
            .on_click(move |_, window, cx| {
                let _ = surface.update(cx, |this, cx| {
                    this.toggle(&id, message.as_deref(), window, cx);
                });
            })
            .child(
                h_flex()
                    .w_full()
                    .items_start()
                    .gap(space::SIBLING)
                    .pl(inset(indent, 0.))
                    .child(dot(row, shown, cx))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(
                                h_flex()
                                    .w_full()
                                    .gap(space::SIBLING)
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .when(!open, Styled::truncate)
                                            .text_sm()
                                            .when(!on_path, |text| {
                                                text.text_color(theme.muted_foreground)
                                            })
                                            .when(!row.is_turn(), |text| {
                                                text.text_xs().text_color(theme.muted_foreground)
                                            })
                                            .child(title),
                                    )
                                    .child(marker),
                            )
                            .children(detail.map(|detail| {
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(detail)
                            })),
                    ),
            );
        // As wide as the list, which lays a row out at the width it asks
        // for: its title truncates, and its moves wrap, at the panel's edge.
        v_flex()
            .id(SharedString::from(format!(
                "history-entry-{}",
                row.id().as_str()
            )))
            .w_full()
            .child(item)
            .children(actions)
            .into_any_element()
    }

    /// What the row of a handoff that made `moves` says, naming its models
    /// as the transcript does.
    fn handoff_label(&self, moves: &HandoffMove, cx: &App) -> Label {
        let view = self.view.upgrade();
        let labels = view.as_ref().map(|view| view.read(cx).model_labels(cx));
        labels
            .unwrap_or(ModelLabels::new(None, &[], &[], previews::previews(cx)))
            .moved("Handed off", moves)
    }

    /// What open row `row` offers: its prompt's moves on the current path,
    /// or the switch to its branch off it.
    fn render_actions(&self, row: TreeRow<'_>, shown: Shown, indent: usize) -> AnyElement {
        let id = row.id().as_str();
        let prompt = row.prompt();
        let mut buttons: Vec<Button> = Vec::new();
        if !row.on_current_path() {
            let view = self.view.clone();
            let node = row.id().clone();
            buttons.push(
                Button::new(SharedString::from(format!("history-switch-{id}")))
                    .outline()
                    .with_size(TOOL)
                    .icon(Lucide::GitFork)
                    .label("Switch to this branch")
                    .on_click(move |_, window, cx| {
                        let _ = view.update(cx, |view, cx| view.switch_branch(&node, window, cx));
                    }),
            );
        } else if let (Some(prompt), Some(marks)) = (prompt, shown.offered) {
            let take = |kind: MoveKind| {
                let view = self.view.clone();
                let action = Move {
                    prompt: SharedString::from(prompt.message.as_str().to_owned()),
                    kind,
                };
                move |_: &_, window: &mut Window, cx: &mut App| {
                    let _ = view.update(cx, |view, cx| view.take_move(&action, window, cx));
                }
            };
            if marks.continues {
                buttons.push(
                    Button::new(SharedString::from(format!("history-continue-{id}")))
                        .outline()
                        .with_size(TOOL)
                        .icon(Lucide::GitFork)
                        .label("Continue from here")
                        .on_click(take(MoveKind::Continue)),
                );
            }
            if marks.edits {
                buttons.push(
                    Button::new(SharedString::from(format!("history-edit-{id}")))
                        .ghost()
                        .with_size(TOOL)
                        .icon(Lucide::Pencil)
                        .label("Edit and resend")
                        .on_click(take(MoveKind::Edit)),
                );
            }
            if marks.rewinds {
                buttons.push(
                    Button::new(SharedString::from(format!("history-rewind-{id}")))
                        .ghost()
                        .with_size(TOOL)
                        .icon(Lucide::Undo2)
                        .label("Rewind to before…")
                        .on_click(take(MoveKind::Rewind)),
                );
            }
        }
        // Laid out as the list item lays out its row, so it starts under
        // the title.
        h_flex()
            .px_3()
            .pb_2()
            .gap(space::SIBLING)
            .child(div().flex_none().w(inset(indent, DOT_REMS)))
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .flex_wrap()
                    .gap(space::PART)
                    .children(
                        buttons
                            .into_iter()
                            .map(|button| button.disabled(shown.moves == Moves::Wait)),
                    ),
            )
            .into_any_element()
    }
}

/// How a row of the outline shows.
#[derive(Clone, Copy)]
struct Shown {
    /// What its prompt's message offers, for a row on the current path.
    offered: Option<Marks>,
    /// It is the row the conversation continues from.
    current: bool,
    moves: Moves,
    /// Now, in Unix seconds, which its age counts to.
    now: i64,
}

/// The outline of `tree`, the session's start left out: it has nothing to
/// show or do.
fn lines(tree: &SessionTree) -> Rc<[Line]> {
    tree.outline()
        .into_iter()
        .filter(|outlined| !matches!(outlined.row.wire().content, TreeRowContent::SessionStart))
        .map(|outlined| Line {
            id: outlined.row.id().clone(),
            indent: outlined.indent,
            branches: outlined.branches,
        })
        .collect()
}

/// "4 turns · 1 branch": what `lines`, the outline of `tree`, holds.
fn summary(tree: &SessionTree, lines: &[Line]) -> SharedString {
    let turns = lines
        .iter()
        .filter(|line| tree.row(&line.id).is_some_and(|row| row.is_turn()))
        .count();
    let branches = lines.iter().filter(|line| line.branches).count();
    format!(
        "{} · {}",
        counted(turns, "turn"),
        counted(branches, "branch")
    )
    .into()
}

/// `indent` branches in, at most [`MAX_INDENT`], and `more` rems.
fn inset(indent: usize, more: f32) -> gpui_kit::Rems {
    let indent = u16::try_from(indent).unwrap_or(u16::MAX).min(MAX_INDENT);
    rems(f32::from(indent) * INDENT_REMS + more)
}

/// The whole of `row`'s prompt, as far as the tree keeps it, which an open
/// row shows in place of its first line.
fn whole(row: TreeRow<'_>) -> Option<SharedString> {
    let text = row.prompt()?.text.trim();
    (!text.is_empty()).then(|| text.to_owned().into())
}

/// What row `row`, but a handoff's, says on its first line: its prompt's
/// first line, or the compaction it is.
fn title(row: TreeRow<'_>) -> SharedString {
    match &row.wire().content {
        TreeRowContent::Compaction(counts) => format!(
            "Compacted context · {} → {}",
            counts.previous_messages,
            counted(counts.current_messages, "message")
        )
        .into(),
        TreeRowContent::Turn(_) => {
            match row
                .prompt()
                .map(|prompt| prompt.text.lines().next().unwrap_or_default())
            {
                Some(line) if !line.trim().is_empty() => line.trim().to_owned().into(),
                Some(_) => "A prompt with no text".into(),
                None => "A turn with no prompt".into(),
            }
        }
        // A newer rho's.
        _ => "A step Rho UI can't show".into(),
    }
}

/// What `row`'s turns changed that the tree knows: the file changes their
/// checkpoints hold, a file changed in two turns counted twice, and the
/// tools whose effects a rewind can't undo.
fn changes(row: TreeRow<'_>) -> Option<String> {
    let files: u32 = row
        .checkpoints()
        .iter()
        .map(|checkpoint| checkpoint.files)
        .sum();
    let mut tools: Vec<String> = Vec::new();
    for effect in row
        .checkpoints()
        .iter()
        .flat_map(|checkpoint| &checkpoint.untracked)
    {
        let tool = match effect.kind {
            UntrackedEffectKind::Shell => "shell commands".to_owned(),
            _ => effect.tool.clone(),
        };
        if !tools.contains(&tool) {
            tools.push(tool);
        }
    }
    let files = (files > 0).then(|| counted(files, "file change"));
    let tools = (!tools.is_empty()).then(|| format!("also ran {}", tools.join(", ")));
    match (files, tools) {
        (Some(files), Some(tools)) => Some(format!("{files} · {tools}")),
        (files, tools) => files.or(tools),
    }
}

/// `row`'s mark at the head of its line: filled on the current path, hollow
/// off it, in the accent for the current row, and small for a compaction.
/// Kit's `Tree` nests each row's followers one level in, behind a toggle,
/// where the outline keeps the current path on one line; so the outline,
/// and its dot, are drawn by hand.
fn dot(row: TreeRow<'_>, shown: Shown, cx: &Context<'_, HistorySurface>) -> AnyElement {
    let current = shown.current;
    let theme = cx.theme();
    let size = if row.is_turn() { 0.5 } else { 0.375 };
    let dot = div()
        .size(rems(size))
        .rounded_full()
        .border_1()
        .border_color(if current {
            theme.primary
        } else {
            theme.muted_foreground
        });
    let dot = if current {
        dot.bg(theme.primary)
    } else if row.on_current_path() {
        dot.bg(theme.muted_foreground)
    } else {
        dot
    };
    // Centred on the title's line.
    h_flex()
        .flex_none()
        .w(rems(DOT_REMS))
        .h(rems(1.25))
        .justify_center()
        .child(dot)
        .into_any_element()
}

/// `body` in place of the outline.
fn empty(body: AnyElement) -> AnyElement {
    div()
        .id("history-empty")
        .test_support()
        .size_full()
        .child(body)
        .into_any_element()
}
