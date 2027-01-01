//! The session's background work. What still runs is listed above the
//! composer: the processes, workflow runs and subagents its turns left
//! running, each with a button to stop it. A bot's session lists them in the
//! right panel alone. The right panel's Background surface
//! ([`BackgroundSurface`]) shows both running and ended work. A
//! subagent's row, in any of them, opens the subagent's own session once it
//! has one.
//!
//! Process rows share one snapshot. Only the expanded row reads output.
//!
//! The session's background list says only whether a subagent or workflow
//! run is running or how it ended. The daemon's job list ([`Run`]) adds
//! where a queued run waits and why a failed one failed, which every row
//! shows, and the runs a run started, such as a workflow's agent nodes,
//! which the surface nests under it.

mod output;
pub(crate) mod processes;

use std::rc::Rc;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::{ObservedElement, TestSupportExt as _};
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    empty::{Empty, EmptyDescription, EmptyHeader},
    h_flex,
    scroll::ScrollableElement as _,
    spinner::Spinner,
    v_flex, ActiveTheme as _, Disableable as _, ElementExt as _, Icon, Sizable as _,
    StyledExt as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, rems, AnyElement, App, Div, Entity, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, RenderOnce, SharedString, Stateful, StatefulInteractiveElement as _,
    Styled as _, Window,
};
use rho_ui_core::{
    BackgroundId, BackgroundKind, BackgroundStatus, BackgroundWork, ListedProcess, ProcessState,
    Run, RunStatus, SessionId, SessionProcess,
};

use self::output::OutputView;
use self::processes::{History, Part, Processes};
use crate::design::{space, TOOL};
use crate::session_list::Status;
use crate::sidebar::status_icon;

/// A top-level row's left edge: the surface's `px_4`.
const INSET_REMS: f32 = 1.;
/// How far each level of nesting steps in, and an error line under a row:
/// the row's xsmall icon (0.75 rem) and the gap after it, so it starts
/// under its parent's title.
const STEP_REMS: f32 = 0.75 + space::SIBLING.0;
/// Every row as tall as one with a Stop button: Kit's small button (1.5
/// rem) and the row's `py_0p5` above and below it.
const ROW_REMS: f32 = 1.5 + 0.25;

/// Asks the daemon to stop one piece of work.
pub(crate) type StopHandler = Rc<dyn Fn(&BackgroundId, &mut Window, &mut App)>;

/// What a row opens when clicked.
#[derive(Clone, Debug)]
pub(crate) enum Opens {
    Waiting(SessionId),
    /// A subagent's session, with the subagent's task.
    Session {
        session: SessionId,
        title: SharedString,
    },
    /// A process's output, by the process's ID.
    Output(String),
}

/// Opens what a row opens.
pub(crate) type OpenHandler = Rc<dyn Fn(&Opens, &mut Window, &mut App)>;

/// What a row shows of one piece of work.
struct Row {
    kind: BackgroundKind,
    title: SharedString,
    status: SharedString,
    state: RowState,
    opens: Option<Opens>,
    /// The runs it started, which a nesting list shows under it.
    runs: Vec<Run>,
}

enum RowState {
    Running { preview: Option<SharedString> },
    Failed { reason: SharedString },
    Finished,
    Waiting(Status),
}

impl Row {
    /// `listed` work, its process's row opening its output where `output`
    /// says it can.
    fn new(listed: &Listed, output: OpensOutput, stop: Stop) -> Self {
        let Listed { work, run, process } = listed;
        let run = run.as_ref();
        let name = process
            .as_ref()
            .and_then(|p| p.title.as_deref())
            .or(work.process_title());
        let title: SharedString = name.unwrap_or(work.title()).to_owned().into();
        let opens = match (work.session(), work.id().key()) {
            (Some(session), _) => Some(Opens::Session {
                session,
                title: title.clone(),
            }),
            (None, Some((BackgroundKind::Process, id))) if output == OpensOutput::Yes => {
                Some(Opens::Output(id.to_owned()))
            }
            _ => None,
        };
        let snapshot = process.as_ref().map(|p| &p.process);
        let mut status = status_label(work, snapshot, stop);
        let state = if work.status() == BackgroundStatus::Running {
            if let Some(process) = snapshot.filter(|_| stop != Stop::Asked) {
                status = crate::time::elapsed(process.elapsed_seconds)
                    .unwrap_or_else(|| format!("{}s", process.elapsed_seconds));
            }
            RowState::Running {
                preview: process
                    .as_ref()
                    .and_then(|p| p.preview.clone())
                    .map(Into::into),
            }
        } else if failed(work) {
            let reason = run
                .and_then(|r| error(r.status()))
                .unwrap_or_else(|| status.into());
            status = work.ended_at().map_or_else(String::new, |at| {
                let seconds = crate::time::now_unix() - at.timestamp();
                if seconds < 60 {
                    "just now".to_owned()
                } else {
                    format!("{} ago", crate::time::relative_age(seconds))
                }
            });
            RowState::Failed { reason }
        } else {
            RowState::Finished
        };
        let row = Self {
            kind: work.kind(),
            title,
            status: status.into(),
            state,
            opens,
            runs: run.map_or_else(Vec::new, |run| run.runs().to_vec()),
        };
        // The job list says more while a run waits for a slot, and how a
        // run ended after the session forgot it.
        let says_more = |status: &&RunStatus| match work.status() {
            BackgroundStatus::Running => {
                stop != Stop::Asked && matches!(status, RunStatus::Queued { .. })
            }
            BackgroundStatus::Ended => true,
            _ => false,
        };
        match run.map(Run::status).filter(says_more) {
            Some(status) => row.with_status(status),
            // Where the session's list says it failed, the job list may
            // say why.
            None => row,
        }
    }

    /// A child that waits for the person to open it.
    fn put_off((session, title): &(SessionId, String)) -> Self {
        let (title, needs_you) = (SharedString::from(title), Status::NeedsYou(None));
        Self {
            kind: BackgroundKind::Subagent,
            title,
            status: needs_you.word().into(),
            state: RowState::Waiting(needs_you),
            opens: Some(Opens::Waiting(session.clone())),
            runs: Vec::new(),
        }
    }

    /// A run only the job list names, as a workflow's agent node.
    fn of_run(run: &Run) -> Self {
        let title = run.title().unwrap_or(match run.kind() {
            BackgroundKind::Workflow => "Workflow",
            _ => "Subagent",
        });
        Self {
            kind: run.kind(),
            title: title.to_owned().into(),
            status: SharedString::default(),
            state: RowState::Finished,
            opens: run.session().map(|session| Opens::Session {
                session,
                title: title.to_owned().into(),
            }),
            runs: run.runs().to_vec(),
        }
        .with_status(run.status())
    }

    /// The row as the job list's `status` says.
    fn with_status(self, status: &RunStatus) -> Self {
        Self {
            status: run_label(status).into(),
            state: match status {
                RunStatus::Failed { .. } => RowState::Failed {
                    reason: error(status).unwrap_or_else(|| "Failed".into()),
                },
                RunStatus::Queued { .. } | RunStatus::Running => {
                    RowState::Running { preview: None }
                }
                RunStatus::Completed | RunStatus::Cancelled => RowState::Finished,
            },
            ..self
        }
    }

    /// The row named `id`, with `trailing` at its end, and under it why it
    /// failed; with `nest`, then the rows of the runs it started, named
    /// `id-run-N`, each `depth` steps further in.
    fn render_tree(
        &self,
        id: &str,
        depth: u16,
        trailing: Option<AnyElement>,
        nest: Nest,
        open: &OpenHandler,
        cx: &App,
    ) -> Vec<AnyElement> {
        let indent = rems(INSET_REMS + STEP_REMS * f32::from(depth));
        let mut rows = vec![self
            .render(id.to_owned().into(), open, cx)
            .pl(indent)
            .pr_4()
            .children(trailing)
            .into_any_element()];
        if nest == Nest::Runs {
            for (ix, run) in self.runs.iter().enumerate() {
                let id = format!("{id}-run-{ix}");
                rows.extend(Self::of_run(run).render_tree(&id, depth + 1, None, nest, open, cx));
            }
        }
        rows
    }

    /// Icon, title and status, labelled "title: status" for UI tests. A
    /// row that opens something opens it with `open`.
    fn render(
        &self,
        id: SharedString,
        open: &OpenHandler,
        cx: &App,
    ) -> ObservedElement<Stateful<Div>> {
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let mark = match self.state {
            RowState::Waiting(status) => Some(status_icon(status, theme)),
            _ => None,
        };
        let status_color: Hsla = mark.map_or(muted, |(_, color)| color);
        let icon = match self.state {
            RowState::Running { .. } if self.kind == BackgroundKind::Process => Spinner::new()
                .icon(Icon::new(Lucide::LoaderCircle))
                .small()
                .color(theme.success)
                .into_any_element(),
            RowState::Failed { .. } => Icon::new(Lucide::CircleX)
                .small()
                .text_color(theme.danger)
                .into_any_element(),
            _ => kind_icon(self.kind)
                .small()
                .text_color(muted)
                .into_any_element(),
        };
        let preview = match &self.state {
            RowState::Running { preview } => preview.clone(),
            _ => None,
        };
        let error = match &self.state {
            RowState::Failed { reason } => Some(
                div()
                    .id(SharedString::from(format!("{id}-error")))
                    .test_support()
                    .aria_label(reason.clone())
                    .text_xs()
                    .text_color(theme.danger)
                    .child(reason.clone()),
            ),
            _ => None,
        };
        let hover = theme.list_hover;
        h_flex()
            .id(id)
            .test_support()
            .aria_label(format!("{}: {}", self.title, self.status))
            .min_h(rems(ROW_REMS))
            .py_0p5()
            .gap(space::SIBLING)
            .rounded(theme.radius)
            .text_sm()
            .text_color(theme.foreground)
            .when_some(self.opens.clone(), |this, opens| {
                let open = Rc::clone(open);
                this.cursor_pointer()
                    .hover(move |style| style.bg(hover))
                    .on_click(move |_, window, cx| open(&opens, window, cx))
            })
            .items_start()
            .child(
                div()
                    .h_6()
                    .flex()
                    .items_center()
                    .flex_shrink_0()
                    .child(icon),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .h_6()
                            .line_height(rems(1.5))
                            .truncate()
                            .child(self.title.clone()),
                    )
                    .children(error)
                    .when_some(preview, |this, preview| {
                        this.child(div().truncate().text_xs().text_color(muted).child(preview))
                    }),
            )
            .child(
                h_flex()
                    .flex_shrink_0()
                    .gap(space::PART)
                    .text_xs()
                    .h_6()
                    .text_color(status_color)
                    .children(mark.map(|(icon, _)| Icon::new(icon).xsmall()))
                    .child(self.status.clone()),
            )
    }
}

/// Whether a row lists the runs its work started under it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Nest {
    Runs,
    None,
}

/// Whether a process's row opens its output: not where the output can't
/// show, as in a side chat, whose panel shows its session's surfaces.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OpensOutput {
    Yes,
    No,
}

/// Whether a row offers to stop its work.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Stop {
    /// It ended, or is a kind this client can't stop.
    Never,
    /// It runs.
    Offered,
    /// The stop was asked for; the work has not ended yet.
    Asked,
}

/// What the rows of a session's background work read besides the work
/// itself.
pub(crate) struct Sources<'a> {
    /// The session's runs, as the daemon's job list says.
    pub(crate) runs: &'a [Run],
    /// The session's processes, as the daemon last read them.
    pub(crate) processes: &'a Processes,
    pub(crate) entity: &'a Entity<Processes>,
    /// Whether a process's row opens its output.
    pub(crate) output: OpensOutput,
}

impl Sources<'_> {
    /// `work`, with what the job list and the daemon's read of its
    /// processes say of it.
    fn listed(&self, work: &BackgroundWork) -> Listed {
        let process = match work.id().key() {
            Some((BackgroundKind::Process, id)) => self.processes.process(id).cloned(),
            _ => None,
        };
        Listed {
            work: work.clone(),
            run: self.runs.iter().find(|run| run.id() == work.id()).cloned(),
            process,
        }
    }
}

/// One piece of work as its session lists it, with what the job list says
/// of it if it is a run, and the daemon's read of it if it is a process.
struct Listed {
    work: BackgroundWork,
    run: Option<Run>,
    process: Option<ListedProcess>,
}

/// The session's running background work, oldest first within each kind,
/// as the daemon lists it, after its children that need the person.
#[derive(IntoElement)]
pub(crate) struct BackgroundList {
    /// The children that wait for the person to open them.
    put_off: Vec<Row>,
    /// The running work.
    running: Vec<Listed>,
    processes: Entity<Processes>,
    /// Whether a process's row opens its output.
    output: OpensOutput,
    /// The work the user asked to stop, and how to ask; `None` where
    /// nothing can be stopped from here.
    stop: Option<(Vec<BackgroundId>, StopHandler)>,
    on_open: OpenHandler,
    /// The list's element ID, and the start of its rows'.
    ids: &'static str,
    nest: Nest,
}

impl BackgroundList {
    /// The children `put_off`, with their titles, and the running work in
    /// `work`, with what `sources` say of it, each row opening what it
    /// opens with `on_open`; `None` without any.
    /// Nothing offers to stop until [`Self::stoppable`].
    pub(crate) fn new(
        work: &[BackgroundWork],
        put_off: &[(SessionId, String)],
        sources: &Sources<'_>,
        on_open: OpenHandler,
    ) -> Option<Self> {
        let running: Vec<_> = work
            .iter()
            .filter(|work| work.status() == BackgroundStatus::Running)
            .map(|work| sources.listed(work))
            .collect();
        let put_off: Vec<_> = put_off.iter().map(Row::put_off).collect();
        (!running.is_empty() || !put_off.is_empty()).then_some(Self {
            put_off,
            running,
            processes: sources.entity.clone(),
            output: sources.output,
            stop: None,
            on_open,
            ids: "background",
            nest: Nest::None,
        })
    }

    /// Names the list `ids` and its rows `ids-N`, in place of
    /// `background`, so a second list on screen has IDs of its own, and
    /// lists each row's runs under it.
    fn nested(mut self, ids: &'static str) -> Self {
        self.ids = ids;
        self.nest = Nest::Runs;
        self
    }

    /// Offers to stop each piece of work that can be, with `on_stop`.
    /// `stopping` holds the work the user asked to stop.
    pub(crate) fn stoppable(mut self, stopping: &[BackgroundId], on_stop: StopHandler) -> Self {
        self.stop = Some((stopping.to_vec(), on_stop));
        self
    }
}

impl RenderOnce for BackgroundList {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let part = match self.nest {
            Nest::None => Part::Composer,
            Nest::Runs => Part::Panel,
        };
        let drawn = Processes::drawn(&self.processes, part, window, cx);
        let (stop, on_open, ids) = (self.stop, self.on_open, self.ids);
        // Keeps the status in the lane of the rows that can stop: the size
        // of a TOOL icon button (Kit's small, `size_6`).
        let lane = || div().flex_shrink_0().size_6().into_any_element();
        let mut rows = Vec::new();
        for (ix, row) in self.put_off.iter().enumerate() {
            let id = format!("{ids}-put-off-{ix}");
            rows.extend(row.render_tree(&id, 0, Some(lane()), self.nest, &on_open, cx));
        }
        for (ix, listed) in self.running.iter().enumerate() {
            let work = &listed.work;
            let offer = stop.as_ref().filter(|_| work.can_stop());
            let state = match offer {
                None => Stop::Never,
                Some((asked, _)) if asked.contains(work.id()) => Stop::Asked,
                Some(_) => Stop::Offered,
            };
            let trailing = match offer {
                Some((_, on_stop)) => {
                    stop_button(format!("{ids}-stop-{ix}"), work, state, on_stop).into_any_element()
                }
                None => lane(),
            };
            let mut row = Row::new(listed, self.output, state);
            let output = (self.nest == Nest::Runs)
                .then(|| detail(&self.processes, work, cx))
                .flatten();
            if output.is_some() {
                row.state = RowState::Running { preview: None };
            }
            rows.extend(row.render_tree(
                &format!("{ids}-{ix}"),
                0,
                Some(trailing),
                self.nest,
                &on_open,
                cx,
            ));
            rows.extend(output);
        }
        v_flex()
            .id(ids)
            .test_support()
            .on_prepaint(drawn)
            .w_full()
            .gap_1()
            .children(rows)
    }
}

/// The button that stops `work`, named `id`, disabled once the stop was
/// asked for. It keeps its click from the row under it, which opens what
/// the row shows.
fn stop_button(
    id: impl Into<SharedString>,
    work: &BackgroundWork,
    state: Stop,
    on_stop: &StopHandler,
) -> Button {
    let (on_stop, work) = (Rc::clone(on_stop), work.id().clone());
    Button::new(id.into())
        .ghost()
        .with_size(TOOL)
        .icon(Lucide::Square)
        .accessibility_label("Stop")
        .tooltip("Stop")
        .disabled(state == Stop::Asked)
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            on_stop(&work, window, cx);
        })
}

/// The session’s work, with one inline output and a separate history fold.
#[derive(IntoElement)]
pub(crate) struct BackgroundSurface {
    running: Option<BackgroundList>,
    attention: Vec<Listed>,
    finished_count: usize,
    finished: Vec<Listed>,
    dropped: u64,
    processes: Entity<Processes>,
    on_open: OpenHandler,
}

fn expanded(processes: &Processes, work: &BackgroundWork) -> bool {
    processes
        .followed()
        .is_some_and(|f| work.id().key() == Some((BackgroundKind::Process, f.log.id())))
}

fn detail(processes: &Entity<Processes>, work: &BackgroundWork, cx: &App) -> Option<AnyElement> {
    expanded(processes.read(cx), work).then(|| {
        OutputView {
            processes: processes.clone(),
            command: work
                .id()
                .key()
                .and_then(|(_, id)| processes.read(cx).process(id))
                .map_or_else(|| work.title().to_owned(), |p| p.process.command.clone())
                .into(),
        }
        .into_any_element()
    })
}

impl BackgroundSurface {
    pub(crate) fn new<'a>(
        work: &[BackgroundWork],
        ended: impl DoubleEndedIterator<Item = &'a BackgroundWork>,
        dropped: u64,
        sources: &Sources<'_>,
        on_open: OpenHandler,
    ) -> Self {
        let today = chrono::Local::now().date_naive();
        let mut found_today = false;
        let mut attention = Vec::new();
        let mut finished = Vec::new();
        let mut finished_count = 0;
        for item in ended.rev() {
            if failed(item) {
                let ended_today = item
                    .ended_at()
                    .is_some_and(|at| at.with_timezone(&chrono::Local).date_naive() == today);
                let newest = ended_today && !found_today;
                found_today |= ended_today;
                let pending = work
                    .iter()
                    .any(|pending| pending.id() == item.id() && failed(pending));
                if newest || pending {
                    attention.push(sources.listed(item));
                    continue;
                }
            }
            finished_count += 1;
            if sources.processes.history == History::Open || expanded(sources.processes, item) {
                finished.push(sources.listed(item));
            }
        }
        Self {
            running: BackgroundList::new(work, &[], sources, Rc::clone(&on_open))
                .map(|list| list.nested("panel-background")),
            finished_count,
            attention,
            finished,
            dropped,
            processes: sources.entity.clone(),
            on_open,
        }
    }

    pub(crate) fn stoppable(mut self, stopping: &[BackgroundId], on_stop: StopHandler) -> Self {
        self.running = self.running.map(|list| list.stoppable(stopping, on_stop));
        self
    }

    fn rows(&self, items: &[Listed], ids: &str, cx: &App) -> Vec<AnyElement> {
        let mut rows = Vec::new();
        for (ix, listed) in items.iter().enumerate() {
            let row = Row::new(listed, OpensOutput::Yes, Stop::Never);
            rows.extend(row.render_tree(
                &format!("{ids}-{ix}"),
                0,
                None,
                Nest::Runs,
                &self.on_open,
                cx,
            ));
            rows.extend(detail(&self.processes, &listed.work, cx));
        }
        rows
    }
}

impl RenderOnce for BackgroundSurface {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let open = self.processes.read(cx).history == History::Open;
        let has_history = self.finished_count > 0 || self.dropped > 0;
        if self.running.is_none() && self.attention.is_empty() && !has_history {
            return div()
                .id("panel-background-surface")
                .test_support()
                .size_full()
                .child(
                    Empty::new().h_full().header(
                        EmptyHeader::new()
                            .description(EmptyDescription::new().child("No background work yet")),
                    ),
                )
                .into_any_element();
        }
        let muted = cx.theme().muted_foreground;
        let heading = move |text: &'static str| {
            div()
                .px_4()
                .text_xs()
                .font_semibold()
                .text_color(muted)
                .child(text)
        };
        let attention = self.rows(&self.attention, "panel-failed", cx);
        let finished = self.rows(&self.finished, "panel-ended", cx);
        let processes = self.processes;
        let lists = v_flex()
            .id("panel-background-surface")
            .test_support()
            .py_3()
            .gap_3()
            .when_some(self.running, |this, running| {
                this.child(
                    v_flex()
                        .gap(space::SIBLING)
                        .child(heading("Running"))
                        .child(running),
                )
            })
            .when(!attention.is_empty(), |this| {
                this.child(
                    v_flex()
                        .gap(space::SIBLING)
                        .child(heading("Needs a look"))
                        .children(attention),
                )
            })
            .when(has_history, |this| {
                this.child(
                    v_flex()
                        .gap_1()
                        .child(
                            h_flex().px_2().child(
                                Button::new("panel-finished")
                                    .ghost()
                                    .text_color(muted)
                                    .small()
                                    .icon(if open {
                                        Lucide::ChevronDown
                                    } else {
                                        Lucide::ChevronRight
                                    })
                                    .label("Finished")
                                    .on_click(move |_, _, cx| {
                                        processes.update(cx, Processes::toggle_history);
                                    }),
                            ),
                        )
                        .children(finished)
                        .when(open && self.dropped > 0, |this| {
                            this.child(
                                div()
                                    .id("panel-ended-dropped")
                                    .test_support()
                                    .px_4()
                                    .text_xs()
                                    .text_color(muted)
                                    .child("Older finished work is no longer kept."),
                            )
                        }),
                )
            });
        div()
            .size_full()
            .overflow_y_scrollbar()
            .child(lists)
            .into_any_element()
    }
}

fn status_label(work: &BackgroundWork, process: Option<&SessionProcess>, stop: Stop) -> String {
    let failed_as = process.and_then(|process| match process.state {
        ProcessState::TimedOut => Some("Timed out"),
        ProcessState::FailedToStart => Some("Failed to start"),
        _ => None,
    });
    if let (BackgroundStatus::Failed, Some(word)) = (work.status(), failed_as) {
        return word.to_owned();
    }
    match (work.status(), work.exit_code()) {
        (BackgroundStatus::Running, _) if stop == Stop::Asked => "Stopping…".to_owned(),
        (BackgroundStatus::Running, _) => "Running".to_owned(),
        (BackgroundStatus::Completed, Some(0) | None) => "Done".to_owned(),
        (BackgroundStatus::Completed | BackgroundStatus::Failed, Some(code)) => {
            format!("Exited {code}")
        }
        (BackgroundStatus::Failed, None) => "Failed".to_owned(),
        (BackgroundStatus::Cancelled, _) => "Stopped".to_owned(),
        (BackgroundStatus::Ended, _) => "Ended".to_owned(),
    }
}

fn is_live(state: ProcessState) -> bool {
    matches!(state, ProcessState::Starting | ProcessState::Running)
}

/// How a run is doing, in words, from the job list.
fn run_label(status: &RunStatus) -> String {
    match status {
        RunStatus::Queued { place } => crate::session_list::queued(*place),
        RunStatus::Running => "Running".to_owned(),
        RunStatus::Completed => "Done".to_owned(),
        RunStatus::Failed { .. } => "Failed".to_owned(),
        RunStatus::Cancelled => "Stopped".to_owned(),
    }
}

/// Why a run failed, if the job list says it did and why.
fn error(status: &RunStatus) -> Option<SharedString> {
    match status {
        RunStatus::Failed { error: Some(error) } => Some(error.clone().into()),
        _ => None,
    }
}

/// Whether the work ended badly: it failed, or its process exited nonzero.
fn failed(work: &BackgroundWork) -> bool {
    match work.status() {
        BackgroundStatus::Failed => true,
        BackgroundStatus::Completed => work.exit_code().is_some_and(|code| code != 0),
        BackgroundStatus::Running | BackgroundStatus::Cancelled | BackgroundStatus::Ended => false,
    }
}

fn kind_icon(kind: BackgroundKind) -> Icon {
    match kind {
        BackgroundKind::Process => Icon::new(Lucide::SquareTerminal),
        BackgroundKind::Workflow => Icon::new(Lucide::Workflow),
        BackgroundKind::Subagent => Icon::new(Lucide::Bot),
        BackgroundKind::Other => Icon::new(Lucide::Cog),
    }
}
