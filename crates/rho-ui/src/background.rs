//! The session's background work. What still runs is listed above the
//! composer: the processes, workflow runs and subagents its turns left
//! running, each with a button to stop it. A bot's session lists them in the
//! right panel alone. Work leaves that list as it ends;
//! a button in the header opens what ended and how, as the daemon's turn
//! that tells the model can be missed or scroll away. The right panel's
//! Background surface ([`BackgroundSurface`]) shows both lists at once. A
//! subagent's row, in any of them, opens the subagent's own session once it
//! has one.
//!
//! A process's row says how long it has run, and how long it has been
//! quiet, as the daemon reads them now ([`processes`]), and opens its
//! output in the Background surface ([`output`]), in place of the lists,
//! as Files opens a file in place of its tree.
//!
//! The session's background list says only whether a subagent or workflow
//! run is running or how it ended. The daemon's job list ([`Run`]) adds
//! where a queued run waits and why a failed one failed, which every row
//! shows, and the runs a run started, such as a workflow's agent nodes,
//! which the surface nests under it.

mod output;
pub(crate) mod processes;

use std::{rc::Rc, time::Duration};

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::{ObservedElement, TestSupportExt as _};
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    empty::{Empty, EmptyDescription, EmptyHeader},
    h_flex,
    popover::Popover,
    scroll::ScrollableElement as _,
    v_flex, ActiveTheme as _, Disableable as _, Icon, Sizable as _, StyledExt as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, rems, Anchor, AnyElement, App, Div, ElementId, Entity, Hsla, InteractiveElement as _,
    IntoElement, ParentElement as _, RenderOnce, ScrollHandle, SharedString, Stateful,
    StatefulInteractiveElement as _, Styled as _, Window,
};
use rho_ui_core::{
    presentation, BackgroundId, BackgroundKind, BackgroundStatus, BackgroundWork, ProcessState,
    Run, RunStatus, SessionId, SessionProcess,
};

pub(crate) use self::output::BackHandler;
use self::output::OutputView;
use self::processes::Processes;
use crate::design::{space, Touch as _, CHROME, TOOL};
use crate::menus::fit_popover;
use crate::session_list::Status;
use crate::sidebar::status_icon;

/// How long a running process must have written nothing before its status
/// says how long it has been quiet: as rho's terminal UI does
/// (`QUIET_LABEL_AFTER` in rho's `tui/process_panel.rs`), since a pause of
/// seconds is ordinary.
const QUIET_AFTER_SECONDS: u64 = 60;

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
    /// The status as the sidebar marks it, if it wants the person.
    presses: Option<Status>,
    /// Whether it ended badly, which the status also says in words.
    failed: bool,
    /// Why it failed, when the daemon's job list says.
    error: Option<SharedString>,
    /// What a click on the row opens: a subagent's session, or a
    /// process's output.
    opens: Option<Opens>,
    /// The runs it started, which a nesting list shows under it.
    runs: Vec<Run>,
}

impl Row {
    /// `listed` work, its process's row opening its output where `output`
    /// says it can.
    fn new(listed: &Listed, output: OpensOutput, stop: Stop) -> Self {
        let Listed { work, run, process } = listed;
        let (run, process) = (run.as_ref(), process.as_ref());
        let title: SharedString = work.title().to_owned().into();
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
        let status = status_label(work, process, stop);
        let status = match process.and_then(timing) {
            Some(timing) => format!("{status} · {timing}"),
            None => status,
        };
        let row = Self {
            kind: work.kind(),
            title,
            status: status.into(),
            presses: None,
            failed: failed(work),
            error: None,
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
            None => Self {
                error: run
                    .filter(|_| row.failed)
                    .and_then(|run| error(run.status())),
                ..row
            },
        }
    }

    /// A child that waits for the person to open it.
    fn put_off((session, title): &(SessionId, String)) -> Self {
        let (title, needs_you) = (SharedString::from(title), Status::NeedsYou(None));
        Self {
            kind: BackgroundKind::Subagent,
            title,
            status: needs_you.word().into(),
            presses: Some(needs_you),
            failed: false,
            error: None,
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
            presses: None,
            failed: false,
            error: None,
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
            failed: matches!(status, RunStatus::Failed { .. }),
            error: error(status),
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
        if let Some(error) = self.error.clone() {
            rows.push(
                div()
                    .id(SharedString::from(format!("{id}-error")))
                    .test_support()
                    .aria_label(error.clone())
                    // In line with the title, past the icon and the gap.
                    .ml(indent)
                    .pl(rems(STEP_REMS))
                    .pr_4()
                    .text_xs()
                    .text_color(cx.theme().danger)
                    .child(error)
                    .into_any_element(),
            );
        }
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
        let mark = self.presses.map(|status| status_icon(status, theme));
        let status_color: Hsla = match mark {
            Some((_, color)) => color,
            None if self.failed => theme.danger,
            None => muted,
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
            .child(
                kind_icon(self.kind)
                    .xsmall()
                    .flex_shrink_0()
                    .text_color(muted),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .when(self.kind == BackgroundKind::Process, |this| {
                        this.font_family(theme.mono_font_family.clone())
                    })
                    .text_xs()
                    .child(self.title.clone()),
            )
            .child(
                h_flex()
                    .flex_shrink_0()
                    .gap(space::PART)
                    .text_xs()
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
    process: Option<SessionProcess>,
}

/// The session's running background work, oldest first within each kind,
/// as the daemon lists it, after its children that need the person.
#[derive(IntoElement)]
pub(crate) struct BackgroundList {
    /// The children that wait for the person to open them.
    put_off: Vec<Row>,
    /// The running work.
    running: Vec<Listed>,
    /// Whether a process's row opens its output.
    output: OpensOutput,
    /// The work the user asked to stop, and how to ask; `None` where
    /// nothing can be stopped from here.
    stop: Option<(Vec<BackgroundId>, StopHandler)>,
    on_open: OpenHandler,
    /// The list's element ID, and the start of its rows'.
    ids: &'static str,
    nest: Nest,
    /// Whether it is one row high, and scrolls to the others.
    is_low: bool,
    gives_way: bool,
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
            output: sources.output,
            stop: None,
            on_open,
            ids: "background",
            nest: Nest::None,
            is_low: false,
            gives_way: false,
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

    /// Keeps to one row's height, for what needs the rest, and scrolls to the
    /// others, counted beside it.
    pub(crate) fn one_row(mut self) -> Self {
        self.is_low = true;
        self
    }

    /// Shrinks where the view is too short for all rows and the message, down
    /// to one row, and scrolls to the others.
    pub(crate) fn gives_way(mut self) -> Self {
        self.gives_way = true;
        self
    }
}

impl RenderOnce for BackgroundList {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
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
            let row = Row::new(listed, self.output, state);
            rows.extend(row.render_tree(
                &format!("{ids}-{ix}"),
                0,
                Some(trailing),
                self.nest,
                &on_open,
                cx,
            ));
        }
        let list = v_flex()
            .id(ids)
            .test_support()
            .w_full()
            .gap_1()
            .children(rows);
        let more = (self.put_off.len() + self.running.len()).saturating_sub(1);
        if more > 0 && self.gives_way {
            let scroll = window
                .use_keyed_state((ElementId::from(ids), "scroll"), cx, |_, _| {
                    ScrollHandle::new()
                })
                .read(cx)
                .clone();
            return v_flex()
                .relative()
                .min_h(rems(ROW_REMS))
                .child(list.min_h_0().overflow_y_scroll().track_scroll(&scroll))
                .vertical_scrollbar(&scroll)
                .into_any_element();
        }
        if !self.is_low || more == 0 {
            return list.into_any_element();
        }
        h_flex()
            .flex_shrink_0()
            .child(
                list.flex_1()
                    .min_w_0()
                    .h(rems(ROW_REMS))
                    .overflow_y_scroll(),
            )
            .child(
                div()
                    .id("background-more")
                    .test_support()
                    .aria_label(format!("{more} more"))
                    .pr_4()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(format!("+{more}")),
            )
            .into_any_element()
    }
}

/// A header button counting the session's ended background work, opening
/// the list of it, newest first, with how each piece ended.
#[derive(IntoElement)]
pub(crate) struct BackgroundHistory {
    ended: EndedRows,
    on_open: OpenHandler,
}

impl BackgroundHistory {
    /// `ended` with what `sources` say of it; each row opens what it opens
    /// with `on_open`. `dropped` counts the older pieces the daemon no
    /// longer keeps. `None` when nothing ended yet.
    pub(crate) fn new(
        ended: &[BackgroundWork],
        dropped: u64,
        sources: &Sources<'_>,
        on_open: OpenHandler,
    ) -> Option<Self> {
        if ended.is_empty() {
            return None;
        }
        Some(Self {
            ended: EndedRows::new(ended, dropped, sources),
            on_open,
        })
    }
}

/// The rows of the ended work, newest first, and under them, when the
/// daemon no longer keeps older pieces, a line that says so.
struct EndedRows {
    rows: Rc<[Row]>,
    dropped: bool,
}

impl EndedRows {
    /// `ended` with what `sources` say of it, after `dropped` older pieces
    /// the daemon no longer keeps.
    fn new(ended: &[BackgroundWork], dropped: u64, sources: &Sources<'_>) -> Self {
        let rows = ended
            .iter()
            .rev()
            .map(|work| Row::new(&sources.listed(work), sources.output, Stop::Never))
            .collect();
        Self {
            rows,
            dropped: dropped > 0,
        }
    }

    fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// The rows, named `ids-N`, each opening what it opens with `open`,
    /// then the line, `ids-dropped`: in line with the rows' titles, where
    /// the older pieces would be, as the process output says it dropped
    /// earlier output.
    fn render(&self, ids: &str, nest: Nest, open: &OpenHandler, cx: &App) -> Vec<AnyElement> {
        let mut rows: Vec<_> = self
            .rows
            .iter()
            .enumerate()
            .flat_map(|(ix, row)| row.render_tree(&format!("{ids}-{ix}"), 0, None, nest, open, cx))
            .collect();
        if self.dropped {
            let note = "Older ended work is no longer kept.";
            rows.push(
                div()
                    .id(SharedString::from(format!("{ids}-dropped")))
                    .test_support()
                    .aria_label(note)
                    .pl(rems(INSET_REMS + STEP_REMS))
                    .pr_4()
                    .pt_1()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(note)
                    .into_any_element(),
            );
        }
        rows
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

impl RenderOnce for BackgroundHistory {
    fn render(self, window: &mut Window, _: &mut App) -> impl IntoElement {
        let (ended, on_open) = (self.ended, self.on_open);
        fit_popover(Popover::new("background-history"), window)
            .anchor(Anchor::TopRight)
            .trigger(
                Button::new("background-history-button")
                    .ghost()
                    .with_size(CHROME)
                    .touch_area(window)
                    .icon(Lucide::ListChecks)
                    .label(ended.rows.len().to_string())
                    .accessibility_label("Ended background work")
                    .tooltip("Ended background work"),
            )
            .content(move |_, _, cx| {
                v_flex()
                    .w(rems(28.))
                    .max_w_full()
                    .min_h_0()
                    .gap_2()
                    .child(
                        div()
                            .text_xs()
                            .font_semibold()
                            .text_color(cx.theme().muted_foreground)
                            .child("Ended background work"),
                    )
                    .child(
                        v_flex()
                            .id("background-history-list")
                            .test_support()
                            .max_h(rems(20.))
                            .overflow_y_scroll()
                            .gap_1()
                            .children(ended.render("background-ended", Nest::None, &on_open, cx)),
                    )
            })
    }
}

/// The session's background work as a surface of the right panel: what
/// runs, each with a button to stop it once [`Self::stoppable`], then what
/// ended, newest first, with how it ended; or, in their place, the output
/// of the process the user follows, as Files shows an open file in place
/// of its tree.
#[derive(IntoElement)]
pub(crate) struct BackgroundSurface(Shows);

/// What the Background surface shows.
enum Shows {
    Lists {
        running: Option<BackgroundList>,
        ended: EndedRows,
        on_open: OpenHandler,
    },
    /// Boxed: it holds the followed work whole.
    Output(Box<OutputView>),
}

impl BackgroundSurface {
    /// `work` is the daemon's list, of which the running work shows, and
    /// `ended` the work seen to end, oldest first, each with what
    /// `sources` say of it, after `dropped` older pieces the daemon no
    /// longer keeps. Each row opens what it opens with `on_open`.
    /// While `processes` follows a process's output, the surface shows it,
    /// with Back, which `on_back` takes.
    pub(crate) fn new(
        work: &[BackgroundWork],
        ended: &[BackgroundWork],
        dropped: u64,
        sources: &Sources<'_>,
        processes: &Entity<Processes>,
        on_open: OpenHandler,
        on_back: BackHandler,
    ) -> Self {
        let followed = sources.processes.followed().and_then(|followed| {
            let id = BackgroundId::process(followed.log.id().to_owned());
            work.iter().chain(ended).find(|work| *work.id() == id)
        });
        if let Some(work) = followed {
            let listed = sources.listed(work);
            let view = OutputView::new(processes.clone(), listed, on_back);
            return Self(Shows::Output(Box::new(view)));
        }
        Self(Shows::Lists {
            running: BackgroundList::new(work, &[], sources, Rc::clone(&on_open))
                .map(|list| list.nested("panel-background")),
            ended: EndedRows::new(ended, dropped, sources),
            on_open,
        })
    }

    /// Offers to stop the running work; see [`BackgroundList::stoppable`].
    pub(crate) fn stoppable(self, stopping: &[BackgroundId], on_stop: StopHandler) -> Self {
        Self(match self.0 {
            Shows::Lists {
                running,
                ended,
                on_open,
            } => Shows::Lists {
                running: running.map(|list| list.stoppable(stopping, on_stop)),
                ended,
                on_open,
            },
            Shows::Output(view) => Shows::Output(Box::new(view.stoppable(stopping, on_stop))),
        })
    }
}

impl RenderOnce for BackgroundSurface {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let (running, ended, on_open) = match self.0 {
            Shows::Lists {
                running,
                ended,
                on_open,
            } => (running, ended, on_open),
            Shows::Output(view) => return (*view).into_any_element(),
        };
        if running.is_none() && ended.is_empty() {
            return div()
                .id("panel-background-surface")
                .test_support()
                .size_full()
                .child(Empty::new().h_full().header(EmptyHeader::new().description(
                    EmptyDescription::new().child("No background work in this session yet."),
                )))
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
        let lists = v_flex()
            .id("panel-background-surface")
            .test_support()
            .py_3()
            .gap_4()
            .when_some(running, |this, running| {
                this.child(
                    v_flex()
                        .gap(space::SIBLING)
                        .child(heading("Running"))
                        .child(running),
                )
            })
            .when(!ended.is_empty(), |this| {
                this.child(v_flex().gap(space::SIBLING).child(heading("Ended")).child(
                    v_flex().gap(space::PART).children(ended.render(
                        "panel-ended",
                        Nest::Runs,
                        &on_open,
                        cx,
                    )),
                ))
            });
        // Kit's scrollbar takes the scrolled element's ID: the surface's,
        // which UI tests find, goes inside it.
        div()
            .size_full()
            .overflow_y_scrollbar()
            .child(lists)
            .into_any_element()
    }
}

/// How the work is doing, in words: "Running", "Exited 0", "Stopped".
/// A process that failed says how, as the daemon's read of it, `process`,
/// says.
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
        (BackgroundStatus::Completed | BackgroundStatus::Failed, Some(code)) => {
            format!("Exited {code}")
        }
        (BackgroundStatus::Completed, None) => "Done".to_owned(),
        (BackgroundStatus::Failed, None) => "Failed".to_owned(),
        (BackgroundStatus::Cancelled, _) => "Stopped".to_owned(),
        (BackgroundStatus::Ended, _) => "Ended".to_owned(),
    }
}

/// How long `process` has run, and while it runs and has been quiet a
/// while, for how long: "1m 20s", "4m 2s · quiet 3m 10s". `None` for one
/// that never started.
fn timing(process: &SessionProcess) -> Option<String> {
    if process.state == ProcessState::FailedToStart {
        return None;
    }
    let elapsed = presentation::running(Duration::from_secs(process.elapsed_seconds));
    let quiet = process
        .quiet_seconds
        .filter(|&quiet| is_live(process.state) && quiet >= QUIET_AFTER_SECONDS);
    Some(match quiet {
        Some(quiet) => format!(
            "{elapsed} · quiet {}",
            presentation::running(Duration::from_secs(quiet))
        ),
        None => elapsed,
    })
}

/// Whether a process in `state` may still write.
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
