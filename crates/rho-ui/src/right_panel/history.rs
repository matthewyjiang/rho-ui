//! Conversation history, newest first. Only a visible History panel asks
//! for prompt text beyond the summaries used by the transcript's moves.

mod outline;

use chrono::Local;
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputEvent, InputState},
    list::ListItem,
    scroll::ScrollableElement as _,
    spinner::Spinner,
    v_flex, ActiveTheme as _, Disableable as _, Icon, Sizable as _, StyledExt as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, list, rems, AnyElement, App, AppContext as _, Context, Entity, FocusHandle,
    InteractiveElement as _, IntoElement, KeyDownEvent, ListAlignment, ListState,
    ParentElement as _, Pixels, Render, SharedString, Styled, Subscription, Task, WeakEntity,
    Window,
};
use outline::{Group, Line};
use std::collections::HashSet;
use std::rc::Rc;

use rho_ui_core::{
    HandoffMove, SessionTree, TreeNodeId, TreeRow, TreeRowContent, UntrackedEffectKind,
};

use super::{failed_read, message, message_with_action};
use crate::design::space;
use crate::previews;
use crate::session_view::{HistoryShown, Moves, SessionView};
use crate::sidebar::SidebarView;

use crate::transcript::{Label, Marks, ModelLabels, Move, MoveKind};
use crate::updates::UpdateRho;
use crate::words::counted;

/// One text line per level. Leave the rest of the 16 rem minimum panel
/// width for the message and its time, including deeply nested branches.
const INDENT_REMS: f32 = 1.;
const MAX_INDENT: u16 = 4;

enum Text {
    Summary,
    Reading { _task: Task<()> },
    Full(SessionTree),
    Failed,
}

struct Search {
    input: Entity<InputState>,
    count: usize,
    _events: Subscription,
}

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
    text: Text,
    lines: Vec<Line>,
    expanded: HashSet<Group>,
    query: String,
    search: Option<Search>,
    count: usize,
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
            lines: Vec::new(),
            expanded: HashSet::new(),
            search: None,
            count: 0,
            query: String::new(),
            text: Text::Summary,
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
        self.history = Some(shown);
        if same_tree {
            self.remeasure_open();
        } else {
            self.text = Text::Summary;
            self.rebuild();
        }
    }

    fn tree(&self) -> Option<&SessionTree> {
        match (&self.text, &self.history) {
            (Text::Full(tree), _) => Some(tree),
            (_, Some(HistoryShown::Read { tree, .. })) => Some(tree),
            _ => None,
        }
    }

    fn rebuild(&mut self) {
        let Some(tree) = self.tree() else {
            self.lines.clear();
            self.list.reset(0);
            return;
        };
        let lines = outline::lines(tree, &self.expanded, &self.query);
        self.count = tree.rows().filter(TreeRow::is_turn).count();
        let mut top = self.list.logical_scroll_top();
        if top.item_ix > 0 {
            let anchor = self.lines.get(top.item_ix).and_then(Line::entry);
            if let Some(at) =
                anchor.and_then(|id| lines.iter().position(|line| line.entry() == Some(id)))
            {
                top.item_ix = at;
            }
        }
        self.lines = lines;
        self.list.reset(self.lines.len());
        top.item_ix = top.item_ix.min(self.lines.len().saturating_sub(1));
        if top != gpui_kit::ListOffset::default() {
            self.list.scroll_to(top);
        }
    }

    fn read_text(&mut self, cx: &mut Context<'_, Self>) {
        if !matches!(self.text, Text::Summary) {
            return;
        }
        // Old daemons have only summaries. Don't ask them for the same tree twice.
        if !self.tree().is_some_and(|tree| {
            tree.rows()
                .any(|row| row.prompt().is_some_and(|p| p.source.is_some()))
        }) {
            return;
        }
        let Some((daemon, id)) = super::followed(&self.view, cx) else {
            return;
        };
        // A changed summary drops the task, including an answer in flight.
        let task = cx.spawn(async move |this, cx| {
            let text = daemon.history_tree(&id).await;
            let _ = this.update(cx, |this, cx| {
                this.text = match text {
                    Ok(tree)
                        if tree.current().map(|r| r.id())
                            == this.tree().and_then(SessionTree::current).map(|r| r.id()) =>
                    {
                        Text::Full(tree)
                    }
                    _ => Text::Failed,
                };
                this.rebuild();
                cx.notify();
            });
        });
        self.text = Text::Reading { _task: task };
    }

    fn open_index(&self) -> Option<usize> {
        let open = self.open.as_ref()?;
        self.lines
            .iter()
            .position(|line| line.entry() == Some(open))
    }

    fn remeasure_open(&self) {
        if let Some(at) = self.open_index() {
            self.list.remeasure_items(at..at + 1);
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
            // The extra lines and actions get their heights on this paint.
            let surface = cx.weak_entity();
            window.on_next_frame(move |_, cx| {
                let _ = surface.update(cx, |this, cx| {
                    if let Some(at) = this.open_index() {
                        if at + 1 == this.lines.len() {
                            this.list.scroll_to_end();
                        } else {
                            this.list.scroll_to_reveal_item(at);
                        }
                        cx.notify();
                    }
                });
            });
            if let (Some(message), Some(view)) = (message, self.view.upgrade()) {
                view.update(cx, |view, cx| {
                    view.reveal_message(message, window, cx);
                });
            }
        }
        cx.notify();
    }
}

impl Render for HistorySurface {
    fn render(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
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
            HistoryShown::Read { .. } => self.render_tree(window, cx),
        }
    }
}

impl HistorySurface {
    fn render_tree(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> AnyElement {
        self.read_text(cx);
        let count = self.count;
        let hint = || format!("Search {}", counted(count, "message"));
        let search = self.search.get_or_insert_with(|| {
            let input = cx.new(|cx| InputState::new(window, cx).placeholder(hint()));
            let events = cx.subscribe(&input, |this, field, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    this.query = field.read(cx).value().trim().to_lowercase();
                    this.list.scroll_to(gpui_kit::ListOffset::default());
                    this.rebuild();
                    cx.notify();
                }
            });
            Search {
                input,
                count,
                _events: events,
            }
        });
        if search.count != count {
            search.count = count;
            search
                .input
                .update(cx, |input, cx| input.set_placeholder(hint(), window, cx));
        }
        let field = div()
            .id("history-search")
            .test_support()
            .px_4()
            .pt_3()
            .flex_shrink_0()
            .child(
                Input::new(&search.input)
                    .aria_label("Search history")
                    .prefix(Icon::new(Lucide::Search).small())
                    .cleanable(true),
            );
        let render = cx.processor(move |this: &mut Self, at: usize, _: &mut Window, cx| {
            this.render_line(at, cx)
        });
        let list = if self.lines.is_empty() {
            match self.text {
                Text::Failed => div().into_any_element(),
                Text::Reading { .. } => empty(Spinner::new().into_any_element()),
                _ if self.query.is_empty() => empty(message("No history yet", None)),
                _ => empty(message("No matches", None)),
            }
        } else {
            div()
                .id("history-page")
                .test_support()
                .relative()
                .flex_1()
                .min_h_0()
                .track_focus(&self.focus)
                .on_key_down(cx.listener(Self::scroll_key))
                .child(list(self.list.clone(), render).size_full())
                .vertical_scrollbar(&self.list)
                .into_any_element()
        };
        v_flex()
            .size_full()
            .child(field)
            .when(matches!(self.text, Text::Failed), |this| {
                this.child(failed_read(
                    "history",
                    "Couldn't read history.".into(),
                    |retry| {
                        retry.on_click(cx.listener(|this, _, _, cx| {
                            this.text = Text::Summary;
                            cx.notify();
                        }))
                    },
                ))
            })
            .child(list)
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

    fn render_fold(
        &self,
        group: Group,
        label: &str,
        indent: usize,
        cx: &Context<'_, Self>,
    ) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let surface = cx.weak_entity();
        let (kind, id) = match &group {
            Group::Branch(id) => ("branch", id),
            Group::Messages(id) => ("group", id),
        };
        let key = SharedString::from(format!("history-{kind}-{id}"));
        let open = self.expanded.contains(&group) || !self.query.is_empty();
        let row = ListItem::new(key)
            .w_full()
            .min_w_0()
            .pl(inset(indent, 0.5))
            .pr_2()
            .rounded(cx.theme().radius)
            .accessibility_label(label.to_owned())
            .child(
                h_flex()
                    .gap_1()
                    .min_w_0()
                    .w_full()
                    .text_color(muted)
                    .text_xs()
                    .child(
                        Icon::new(if open {
                            Lucide::ChevronDown
                        } else {
                            Lucide::ChevronRight
                        })
                        .xsmall(),
                    )
                    .child(div().flex_1().min_w_0().truncate().child(label.to_owned())),
            );
        let row = row.when(self.query.is_empty(), |row| {
            row.on_click(move |_, window, cx| {
                let _ = surface.update(cx, |this, cx| {
                    window.focus(&this.focus, cx);
                    if !this.expanded.remove(&group) {
                        this.expanded.insert(group.clone());
                    }
                    this.rebuild();
                    cx.notify();
                });
            })
        });
        v_flex().w_full().px_2().child(row).into_any_element()
    }

    fn render_branch(
        &self,
        first: TreeRow<'_>,
        indent: usize,
        cx: &Context<'_, Self>,
    ) -> AnyElement {
        let name = match first.handoff() {
            Some((moves, _)) => self.handoff_label(&moves, cx).to_string(),
            None => title(first).to_string(),
        };
        self.render_fold(
            Group::Branch(first.id().clone()),
            &format!("Other branch · {name}"),
            indent,
            cx,
        )
    }

    fn render_line(&self, at: usize, cx: &Context<'_, Self>) -> AnyElement {
        let content = self.render_content(at, cx);
        if let Some([current, next]) = self.lines.get(at..=at + 1) {
            if current.indent() > next.indent() && !matches!(next, Line::Day(..)) {
                return div().pb_2().child(content).into_any_element();
            }
        }
        content
    }

    fn render_content(&self, at: usize, cx: &Context<'_, Self>) -> AnyElement {
        let (Some(line), Some(HistoryShown::Read { marks, moves, .. }), Some(tree)) =
            (self.lines.get(at), self.history.as_ref(), self.tree())
        else {
            return div().into_any_element();
        };
        let muted = cx.theme().muted_foreground;
        let surface = cx.weak_entity();
        let (id, indent) = match line {
            Line::Day(day, indent) => return day_heading(*day, *indent, cx),
            Line::Messages { id, label, indent } => {
                return self.render_fold(Group::Messages(id.clone()), label, *indent, cx);
            }
            Line::Branch { id, indent } | Line::Entry { id, indent } => (id, *indent),
        };
        let Some(row) = tree.row(id) else {
            return div().into_any_element();
        };
        if matches!(line, Line::Branch { .. }) {
            return self.render_branch(row, indent, cx);
        }
        let clock = outline::time(row).map(|at| at.format("%-I:%M %p").to_string());
        if let Some((moves, _)) = row.handoff() {
            return h_flex()
                .pl(inset(indent, 1.))
                .pr_4()
                .py_1()
                .text_xs()
                .text_color(muted)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(self.handoff_label(&moves, cx).line()),
                )
                .children(clock)
                .into_any_element();
        }
        let open = self.open.as_ref() == Some(id);
        let prompt = row.prompt().filter(|_| row.on_current_path());
        let offered = prompt.and_then(|p| marks.get(p.message.as_str()).copied());
        let shown = Shown {
            offered,
            moves: *moves,
        };
        let message = prompt.map(|p| p.message.as_str().to_owned());
        let title = if open {
            whole(row).unwrap_or_else(|| title(row))
        } else {
            title(row)
        };
        let id = id.clone();
        let quiet = outline::quiet(row).is_some() || row.prompt().is_none();
        let header = h_flex()
            .items_start()
            .gap_3()
            .w_full()
            .text_xs()
            .text_color(muted)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .when(!open, Styled::truncate)
                    .when(!quiet, |d| d.text_sm().text_color(cx.theme().foreground))
                    .child(title.clone()),
            )
            .when(tree.current() == Some(row), |h| h.child("Current"))
            .children(clock);
        let item = ListItem::new(SharedString::from(format!("history-row-{id}")))
            .accessibility_label(title)
            .pl(inset(indent, 0.5))
            .pr_2()
            .py_1()
            .when(open, Styled::py_2)
            .rounded(cx.theme().radius)
            .selected(open)
            .on_click(move |_, window, cx| {
                let _ = surface.update(cx, |this, cx| {
                    this.toggle(&id, message.as_deref(), window, cx);
                });
            })
            .child(v_flex().w_full().gap_2().child(header).when(open, |v| {
                v.when_some(changes(row), |v, detail| {
                    v.child(div().text_xs().text_color(muted).child(detail))
                })
                .children(self.render_actions(row, shown))
            }));
        v_flex()
            .w_full()
            .px_2()
            .when(open, Styled::py_1)
            .child(item)
            .into_any_element()
    }

    /// What the row of a handoff that made `moves` says, naming its models
    /// as the transcript does.
    fn handoff_label(&self, moves: &HandoffMove, cx: &App) -> Label {
        let view = self.view.upgrade();
        let labels = view.as_ref().map(|view| view.read(cx).model_labels(cx));
        labels
            .unwrap_or(ModelLabels::new(None, &[], &[], previews::previews(cx)))
            .switched(moves)
    }

    /// What open row `row` offers: its prompt's moves on the current path,
    /// or the switch to its branch off it.
    fn render_actions(&self, row: TreeRow<'_>, shown: Shown) -> Option<AnyElement> {
        let id = row.id().as_str();
        let prompt = row.prompt();
        let mut buttons: Vec<Button> = Vec::new();
        if !row.on_current_path() {
            let view = self.view.clone();
            let node = row.id().clone();
            buttons.push(
                Button::new(SharedString::from(format!("history-switch-{id}")))
                    .label("Switch to this branch")
                    .on_click(move |_, window, cx| {
                        cx.stop_propagation();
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
                    cx.stop_propagation();
                    let _ = view.update(cx, |view, cx| view.take_move(&action, window, cx));
                }
            };
            if marks.continues {
                buttons.push(
                    Button::new(SharedString::from(format!("history-continue-{id}")))
                        .label("Continue from here")
                        .on_click(take(MoveKind::Continue)),
                );
            }
            if marks.edits {
                buttons.push(
                    Button::new(SharedString::from(format!("history-edit-{id}")))
                        .label("Edit and resend")
                        .on_click(take(MoveKind::Edit)),
                );
            }
            if marks.rewinds {
                buttons.push(
                    Button::new(SharedString::from(format!("history-rewind-{id}")))
                        .label("Rewind…")
                        .on_click(take(MoveKind::Rewind)),
                );
            }
        }
        (!buttons.is_empty()).then(|| {
            h_flex()
                .w_full()
                .min_w_0()
                .flex_wrap()
                .gap(space::SIBLING)
                .children(buttons.into_iter().map(|button| {
                    button
                        .secondary()
                        .xsmall()
                        .h_6()
                        .px_2()
                        .disabled(shown.moves == Moves::Wait)
                }))
                .into_any_element()
        })
    }
}

/// How a row of the outline shows.
#[derive(Clone, Copy)]
struct Shown {
    /// What its prompt's message offers, for a row on the current path.
    offered: Option<Marks>,
    /// It is the row the conversation continues from.
    moves: Moves,
}

/// `indent` branches in, at most [`MAX_INDENT`], and `more` rems.
fn inset(indent: usize, more: f32) -> gpui_kit::Rems {
    let indent = u16::try_from(indent).unwrap_or(u16::MAX).min(MAX_INDENT);
    rems(f32::from(indent) * INDENT_REMS + more)
}

/// The whole of `row`'s prompt, as far as the tree keeps it, which an open
/// row shows in place of its first line.
fn whole(row: TreeRow<'_>) -> Option<SharedString> {
    let text = &row.prompt()?.text;
    (!text.trim().is_empty()).then(|| text.clone().into())
}

fn day_heading(day: chrono::NaiveDate, indent: usize, cx: &App) -> AnyElement {
    let today = Local::now().date_naive();
    let label = if day == today {
        "Today".to_owned()
    } else if Some(day) == today.pred_opt() {
        "Yesterday".to_owned()
    } else {
        day.format("%A, %b %-d").to_string()
    };
    div()
        .pl(inset(indent, 1.))
        .pt_3()
        .pb_1()
        .text_xs()
        .font_semibold()
        .text_color(cx.theme().muted_foreground)
        .child(label)
        .into_any_element()
}

/// The first nonempty line of a collapsed prompt.
fn title(row: TreeRow<'_>) -> SharedString {
    match &row.wire().content {
        TreeRowContent::Turn(_) => {
            match row
                .prompt()
                .map(|prompt| prompt.text.trim_start().lines().next().unwrap_or_default())
            {
                Some(line) if !line.trim().is_empty() => line.trim().to_owned().into(),
                Some(_) => "Message with no text".into(),
                None => "Turn with no message".into(),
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
            UntrackedEffectKind::Shell => "commands".to_owned(),
            _ => effect.tool.clone(),
        };
        if !tools.contains(&tool) {
            tools.push(tool);
        }
    }
    let files = (files > 0).then(|| format!("Changed {}", counted(files, "file")));
    match (files, tools.is_empty()) {
        (Some(files), false) => Some(format!("{files} and ran {}", tools.join(", "))),
        (None, false) => Some(format!("Ran {}", tools.join(", "))),
        (files, true) => files,
    }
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
