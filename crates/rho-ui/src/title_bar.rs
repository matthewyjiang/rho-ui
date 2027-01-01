//! The bar across the top of the main pane: the session's projects, then
//! the path to what the pane shows, each step nested under the one before
//! it, as `rho-ui / Fix the parser / Read the parser` for a subagent's
//! session under the session that started it. A session in several
//! projects heads it with their badges stacked and their names together,
//! as `rho-ui + rho` (see [`crate::project_stack`]). The project can start
//! a new session in it, and shows a card with its branch, where the
//! session works and its repository's web page ([`project_card`]); every
//! step but the last links back to it; controls for what the pane shows sit
//! at the right, and at the right edge, while the right panel is hidden,
//! the toggle that shows it.
//!
//! Short of room, the bar's text gives way first, each part cut with an
//! ellipsis and whole in a tooltip, or the projects' card, the project
//! names harder than the title, which keeps about 20 characters. Narrower
//! still, its parts give way in steps (see [`fit`]): the triggers' button goes compact,
//! then the title gives up its least, then the path goes. The button back
//! to the session above, at the left end, stays at every width.
//!
//! Kit's `Breadcrumb` separates its items with chevrons and gives UI tests
//! no way to find them; this bar uses slashes, and tests find each step.

use std::{cell::Cell, rc::Rc};

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    tooltip::Tooltip,
    ActiveTheme as _, Sizable as _, Size, StyledExt as _, Theme,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    canvas, div, rems, AnyElement, App, Bounds, Div, Entity, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, Pixels, Rems, RenderOnce, SharedString, Stateful,
    StatefulInteractiveElement as _, Styled, Window,
};

use rho_ui_core::Runtime;

use crate::{
    bot_face::face,
    design::{self, space, touch_size, IconLine, OnIconLine as _, Touch as _, CHROME, PANE_INSET},
    logos,
    machines::MachineTag,
    project_stack::{self, Naming, ProjectStack},
    right_panel::{self, PanelLayout},
    window_chrome::{self, MovesWindow as _},
    window_fit::Room,
    workspaces::Workspace,
    GoBack,
};

mod fit;
mod project_card;

pub(crate) use fit::{Step, TitleFit};
pub(crate) use project_card::ProjectCard;

use project_card::{Body, Facts};

/// The height of the window's top row, in rems: this bar, and the
/// sidebar's top row beside it, so the two line up and grow with the UI
/// scale. 44px at the default scale.
pub(crate) const TOP_ROW_REMS: f32 = 2.75;

/// The top row's height in `window`: on a phone's page, what its buttons
/// take at any UI scale.
pub(crate) fn top_row_height(window: &Window) -> Pixels {
    touch_size(rems(TOP_ROW_REMS), window)
}

/// The project badge's side, in rems: the height of a line of the bar's
/// text, so the badge reads as part of the line, where the sidebar's is
/// sized to its smaller text.
const BADGE_REMS: f32 = 1.375;

/// The longest a step above the title runs, in characters, before it is cut
/// with an ellipsis: four or five words of a title, which rho keeps to 80
/// characters, leaving the bar's width to the title on screen. Cut here
/// rather than by a box's width, as GPUI's ellipsis leaves the box's slack
/// as a gap before the next slash.
const PARENT_CHARS: usize = 32;

/// The characters of a long title the bar keeps before it gives up a
/// part; the triggers' button goes compact first.
const TITLE_LEAST_CHARS: usize = 20;

/// The characters of a stub: the least of the project names, and what is
/// left of the title just before the path goes. Three, as four take the
/// path from a phone 330 px wide, which has room for it.
const STUB_CHARS: usize = 3;

/// The runtime's mark after the title, [`RUNTIME_MARK`] (Kit draws a small
/// icon `size_3p5`, 0.875 rem), and the gap before it.
const RUNTIME_REMS: f32 = space::SIBLING.0 + 0.875;

/// A bot's face before the title.
const FACE: Rems = rems(1.25);

/// The runtime's mark: Kit's small icon, 14 px, a step under the title's
/// 16 px text, as the row marks are under their titles.
const RUNTIME_MARK: Size = Size::Small;

/// How much harder than the title the project names give way, by their
/// length: the badges stand for the names, whole in their card.
const GIVES_WAY_HARDER: f32 = 4.;

/// How much harder what gives way first does, as a bot's machine before its
/// name: so much that the other's share of a shortfall rounds to nothing in an
/// `f32`, as a name a fraction of a pixel short already ends in an ellipsis.
pub(crate) const GIVES_WAY_FIRST: f32 = 1e9;

/// Shows what a step links to.
type Go = Rc<dyn Fn(&mut Window, &mut App)>;

/// The title bar of one pane. Build it with [`TitleBar::new`], add the
/// steps above the title with [`TitleBar::parent`], outermost first.
#[derive(IntoElement)]
pub(crate) struct TitleBar {
    /// The title of the session above that Back shows, and what shows it.
    back: Option<(SharedString, Go)>,
    path: Path,
    /// A status mark at the right, before the tools.
    mark: Option<AnyElement>,
    /// Ghost buttons at the right end, before the panel's toggle: one
    /// cluster with it.
    tools: Vec<AnyElement>,
    /// How much of the bar shows, which it measures; all of it, its text
    /// cut, without.
    fit: Option<Entity<TitleFit>>,
}

/// The bar's left part: the projects, the steps above the title, and the
/// title.
struct Path {
    /// The projects' badges and names; `None` while the pane names none,
    /// as a lead's before it has any.
    project: Option<Project>,
    /// The machine the projects' card names.
    machine: Option<MachineTag>,
    /// What a click on the project does, and what it is called; without
    /// it, the project is text.
    on_project: Option<(ProjectClick, Go)>,
    /// The face of the bot whose session it is, in place of the projects,
    /// and its name where the title is another.
    bot: Option<(crate::bot_face::Portrait, Option<SharedString>)>,
    /// The steps between the project and the title, each with what a click
    /// shows.
    parents: Vec<(SharedString, Go)>,
    title: SharedString,
    /// The machine named after the bot's name ([`TitleBar::on_machine`]).
    bot_machine: Option<MachineTag>,
    /// What runs the session, after the title, when it isn't rho's own
    /// loop.
    runtime: Option<Runtime>,
}

/// The projects at the head of the bar.
struct Project {
    stack: ProjectStack,
    names: SharedString,
    /// What their card says of each; a new session starts in the first.
    facts: Vec<Facts>,
    /// What it says, after the first, of the repositories in its folder.
    held: Vec<Facts>,
}

impl TitleBar {
    /// A bar reading `projects / title`, or `title` alone with no
    /// `projects`, whose card names `machine`.
    pub(crate) fn new(
        projects: &[&Workspace],
        title: impl Into<SharedString>,
        machine: Option<MachineTag>,
    ) -> Self {
        Self {
            back: None,
            path: Path {
                project: (!projects.is_empty()).then(|| Project {
                    stack: ProjectStack::new("title-projects", projects, rems(BADGE_REMS))
                        .untipped(),
                    names: project_stack::names(projects, Naming::Short),
                    facts: projects.iter().copied().map(Facts::of).collect(),
                    held: Vec::new(),
                }),
                machine,
                on_project: None,
                bot: None,
                parents: Vec::new(),
                title: title.into(),
                bot_machine: None,
                runtime: None,
            },
            mark: None,
            tools: Vec::new(),
            fit: None,
        }
    }

    /// Names in the card, after the first project, the `repositories` its
    /// folder holds. The bar itself goes on naming the projects alone.
    pub(crate) fn holding(mut self, repositories: &[&Workspace]) -> Self {
        if let Some(project) = &mut self.path.project {
            project.held = repositories.iter().copied().map(Facts::of).collect();
        }
        self
    }

    /// Heads the bar with the face of the bot whose session it is, and its
    /// `name` where the title is another.
    pub(crate) fn bot(
        mut self,
        face: crate::bot_face::Portrait,
        name: Option<SharedString>,
    ) -> Self {
        self.path.bot = Some((face, name));
        self
    }

    /// Names `machine` after the bot's name, for a bot's session, which has
    /// no projects whose card could.
    pub(crate) fn on_machine(mut self, machine: Option<MachineTag>) -> Self {
        self.path.bot_machine = machine;
        self
    }

    /// Says in the card that the session will start in a new worktree of
    /// the first project.
    pub(crate) fn in_new_worktree(mut self) -> Self {
        let facts = self.path.project.as_mut().map(|project| &mut project.facts);
        if let Some(first) = facts.and_then(|facts| facts.first_mut()) {
            first.in_new_worktree();
        }
        self
    }

    /// Adds a button at the left end, before the projects, that goes back to
    /// the session titled `title`, which `go` does.
    pub(crate) fn back(
        mut self,
        title: &SharedString,
        go: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        self.back = Some((title.clone(), Rc::new(go)));
        self
    }

    /// Makes the project a link that starts a new session in it, which `go`
    /// does.
    pub(crate) fn on_project(mut self, go: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.path.on_project = Some((ProjectClick::NewSession, Rc::new(go)));
        self
    }

    /// Makes the project a link that changes the new session's project,
    /// which `go` does: a draft's.
    pub(crate) fn on_change_project(
        mut self,
        go: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        self.path.on_project = Some((ProjectClick::Change, Rc::new(go)));
        self
    }

    /// Adds a step above the title, after those added before it; a click on
    /// it calls `go`.
    pub(crate) fn parent(
        mut self,
        label: impl Into<SharedString>,
        go: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        self.path.parents.push((label.into(), Rc::new(go)));
        self
    }

    /// Names what runs the session after the title: a runtime other than
    /// rho's own loop ([`Runtime::external`]).
    pub(crate) fn runtime(mut self, runtime: Option<Runtime>) -> Self {
        self.path.runtime = runtime;
        self
    }

    /// Shows `mark`, a status, at the right, before the tools.
    pub(crate) fn mark(mut self, mark: Option<AnyElement>) -> Self {
        self.mark = mark;
        self
    }

    /// Ghost buttons at the right end of the bar, before the panel's toggle:
    /// icons, or an icon with a count.
    pub(crate) fn tools(mut self, tools: Vec<AnyElement>) -> Self {
        self.tools = tools;
        self
    }

    /// Gives up parts as `fit` says, and measures the bar into it each
    /// frame. The mark and the tools follow its step themselves.
    pub(crate) fn fit(mut self, fit: Entity<TitleFit>) -> Self {
        self.fit = Some(fit);
        self
    }
}

impl RenderOnce for TitleBar {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self {
            back,
            path,
            mark,
            tools,
            fit,
        } = self;
        if let Some(fit) = &fit {
            let leasts = [Step::Whole, Step::Tight]
                .map(|step| path.least(step, &path.keeps(step, window), window));
            fit.update(cx, |fit, _| fit.follow(leasts));
        }
        let step = fit.as_ref().map_or(Step::Whole, |fit| fit.read(cx).step());
        let keeps = path.keeps(step, window);
        let least = path.least(step, &keeps, window);
        let (path_probe, right_probe, bar_probe) = match fit {
            Some(fit) => {
                let (path, right, bar) = Probes::new(fit, least, window).canvases();
                (Some(path), Some(right), Some(bar))
            }
            None => (None, None, None),
        };
        let stand_in = StandIn::new(&tools, mark.as_ref(), window, cx);
        // At the narrowest, Back leaves the parts right of it the room it
        // can: a tighter inset, and one gap between them, not two.
        let closes_up = back.is_some() && !step.shows_path();
        let start = page_row_start(window);
        // The parts that never shrink: they keep their width past the
        // bar's edge, so the probe reads what they need.
        let right = h_flex()
            .relative()
            .flex_shrink_0()
            .gap(space::SIBLING)
            .children(mark)
            .children(tool_cluster(tools, stand_in, window, cx))
            .map(|right| caption_room(right, stand_in, window, cx))
            .children(right_probe);
        h_flex()
            .id("title-bar")
            .test_support()
            .relative()
            .flex_shrink_0()
            // Its parts give way before they reach its edge, but never
            // draw into the right panel beside it, whatever their sizes.
            .overflow_hidden()
            .h(top_row_height(window))
            .gap(space::SIBLING)
            .map(|bar| match back {
                Some((title, go)) => bar
                    .pl(match start {
                        // One cluster with the button before it.
                        Some(start) => start + space::PART,
                        None if closes_up => space::PART,
                        None => PANE_INSET,
                    })
                    .child(back_button(&title, go).touch_area(window)),
                None => match start {
                    Some(start) => bar.pl(start + space::SIBLING),
                    None => bar.pl_4(),
                },
            })
            .border_b_1()
            .border_color(cx.theme().title_bar_border)
            .child(
                path.render(step, &keeps, window, cx)
                    .when(closes_up, |path| path.ml(-space::SIBLING))
                    .children(path_probe),
            )
            .child(right)
            // Last, so it reads what the other probes measured first.
            .children(bar_probe)
    }
}

impl Path {
    /// The name of the bot that heads the path, where the title is another.
    fn bot_name(&self) -> Option<&SharedString> {
        self.bot.as_ref()?.1.as_ref()
    }

    /// What the names and the title keep at `step`: nothing once the path
    /// goes, though a phone's page still shows the title in what room is left.
    fn keeps(&self, step: Step, window: &Window) -> Keeps {
        if !step.shows_path() {
            return Keeps::default();
        }
        let title_chars = if step.holds_title() {
            TITLE_LEAST_CHARS
        } else {
            STUB_CHARS
        };
        Keeps {
            names: self.project.as_ref().map_or(Pixels::ZERO, |project| {
                keeps(&project.names, STUB_CHARS, FontWeight::NORMAL, window)
            }),
            bot: self.bot_name().map_or(Pixels::ZERO, |name| {
                keeps(name, STUB_CHARS, FontWeight::NORMAL, window)
            }),
            title: keeps(&self.title, title_chars, FontWeight::MEDIUM, window),
        }
    }

    /// The least the path takes at `step`: its projects' badges and the
    /// stub of their names, a bot's face and the stub of its name, a slash
    /// after each step, the title as `step` keeps it, and the runtime's mark.
    fn least(&self, step: Step, keeps: &Keeps, window: &Window) -> Pixels {
        if !step.shows_path() {
            return Pixels::ZERO;
        }
        let (project, bot) = (self.project.as_ref(), self.bot_name());
        let slashes =
            self.parents.len() + usize::from(project.is_some()) + usize::from(bot.is_some());
        let gap = space::GROUP.to_pixels(window.rem_size());
        let slash = design::text_width("/", rems(1.), window) + gap * 2.;
        let face = FACE.to_pixels(window.rem_size()) + gap;
        project.map_or(Pixels::ZERO, |project| project.least(keeps, window))
            + self.bot.as_ref().map_or(Pixels::ZERO, |_| face)
            + keeps.bot
            + slash * slashes
            + self.title_least(keeps, window)
    }

    /// The least of the title and the runtime's mark after it.
    fn title_least(&self, keeps: &Keeps, window: &Window) -> Pixels {
        let runtime = self.runtime.map_or(0., |_| RUNTIME_REMS);
        keeps.title + rems(runtime).to_pixels(window.rem_size())
    }

    /// The path, taking the bar's room up to the mark: only the room, to
    /// move the window by, where `step` doesn't show it. A phone's page has
    /// no sidebar beside it to tell which session it is, so there the title
    /// stays, in what room is left.
    fn render(self, step: Step, keeps: &Keeps, window: &mut Window, cx: &mut App) -> Div {
        let shown = step.shows_path();
        let titled = shown || Room::of(window) == Room::Page;
        let (project_least, title_least) = (
            self.project
                .as_ref()
                .map(|project| project.least(keeps, window)),
            self.title_least(keeps, window),
        );
        let Self {
            project,
            machine,
            on_project,
            bot,
            parents,
            title,
            bot_machine,
            runtime,
        } = self;
        let theme = cx.theme();
        let (muted, foreground) = (theme.muted_foreground, theme.foreground);
        let line = IconLine::of(rems(1.), window, cx);
        let slash = || {
            div()
                .flex_shrink_0()
                .text_color(muted.opacity(0.5))
                .on_icon_line(line)
                .child("/")
        };
        let bot_machine = bot_machine.filter(|_| shown);
        let mut bot_machine = bot_machine.map(|machine| machine_mark(machine, theme));
        let parents = parents
            .into_iter()
            .enumerate()
            .flat_map(|(ix, (label, go))| {
                let step = parent_step(ix, &label, go, line)
                    .text_color(muted)
                    .hover(move |style| style.text_color(foreground))
                    .test_support();
                [step.into_any_element(), slash().into_any_element()]
            });
        let project = project.filter(|_| shown).map(|mut project| {
            project.facts.splice(1..1, project.held);
            let body = Body {
                card: ProjectCard::on_bar(window, cx),
                facts: project.facts,
                machine,
                click: on_project,
            };
            project_step(project.stack, project.names, keeps, body, line, window, cx)
        });
        h_flex()
            .relative()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .h_full()
            .gap(space::GROUP)
            .when_some(project, |bar, project| {
                bar.child(
                    h_flex()
                        .flex_shrink(GIVES_WAY_HARDER)
                        .h_full()
                        .when_some(project_least, Styled::min_w)
                        .child(project),
                )
                .child(slash())
            })
            .when_some(bot.filter(|_| shown), |bar, (of, name)| {
                let step = name.map(|name| {
                    let step = bot_step(name, bot_machine.take(), keeps, line);
                    [step.text_color(muted), slash()]
                });
                bar.child(face(of, FACE))
                    .children(step.into_iter().flatten())
            })
            .when(shown, |bar| bar.children(parents))
            // Takes the bar's room up to the controls, so all of it moves
            // the window where the app draws the title bar. Short of room,
            // it gives way after the project names, down to what `step`
            // keeps of the title.
            .child(
                div()
                    .id("session-title")
                    .test_support()
                    .aria_label(title.clone())
                    .flex_auto()
                    .min_w(if shown { title_least } else { Pixels::ZERO })
                    .h_full()
                    .flex()
                    .items_center()
                    .gap(space::SIBLING)
                    .font_medium()
                    .moves_window(window, cx)
                    .when(titled, |row| {
                        let text = div().id("title-text").on_icon_line(line);
                        let text = whole_on_hover(text, title).min_w(keeps.title);
                        let mark = logos::runtime_mark("title", runtime, RUNTIME_MARK, cx);
                        row.child(text.test_support())
                            .children(bot_machine)
                            .children(mark)
                    }),
            )
    }
}

/// The `ix`th step between the project and the title, which a click `go`es to.
fn parent_step(ix: usize, label: &SharedString, go: Go, line: IconLine) -> Stateful<Div> {
    div()
        .id(SharedString::from(format!("title-parent-{ix}")))
        .aria_label(label.clone())
        .min_w_0()
        .truncate()
        .on_icon_line(line)
        .cursor_pointer()
        .on_click(move |_, window, cx| go(window, cx))
        .child(shorten(label))
}

/// The name of the bot that answers in the channel the title names, and
/// the `machine` it is on ([`machine_mark`]).
fn bot_step(bot: SharedString, machine: Option<Div>, keeps: &Keeps, line: IconLine) -> Div {
    let name = div().id("title-bot").on_icon_line(line);
    h_flex()
        .flex_shrink(GIVES_WAY_HARDER)
        .min_w(keeps.bot)
        .gap(space::SIBLING)
        .child(whole_on_hover(name, bot).min_w(keeps.bot).test_support())
        .children(machine)
}

/// `machine` after a bot's name, in a line with a [`space::SIBLING`] gap.
/// Short of room, it goes before the name is cut, and that gap with it.
fn machine_mark(machine: MachineTag, theme: &Theme) -> Div {
    let tag = machine.element("title-machine".into(), None, theme);
    h_flex()
        .flex_shrink(GIVES_WAY_FIRST)
        .min_w_0()
        .overflow_hidden()
        .ml(-space::SIBLING)
        .child(tag.pl(space::SIBLING).font_normal())
}

/// What measures the bar into its [`TitleFit`] each frame, as it is laid
/// out: where the path starts, how wide the parts right of it are, and
/// how wide the bar is.
struct Probes {
    fit: Entity<TitleFit>,
    /// The path's least at the bar's step, and the gap after it.
    least: Pixels,
    path_left: Rc<Cell<Pixels>>,
    right_width: Rc<Cell<Pixels>>,
}

impl Probes {
    fn new(fit: Entity<TitleFit>, least: Pixels, window: &Window) -> Self {
        let rem = window.rem_size();
        Self {
            fit,
            least: least + space::SIBLING.to_pixels(rem),
            path_left: Rc::default(),
            right_width: Rc::default(),
        }
    }

    /// Canvases filling the path, the parts right of it, and the bar, which
    /// prepaint in that order: the last hands the fit the bar's width and
    /// what its step needs. A step taken notifies once the draw is done,
    /// as a notify while it runs schedules no frame.
    fn canvases(self) -> (impl IntoElement, impl IntoElement, impl IntoElement) {
        let Self {
            fit,
            least,
            path_left,
            right_width,
        } = self;
        let note = |cell: &Rc<Cell<Pixels>>, read: fn(Bounds<Pixels>) -> Pixels| {
            let cell = Rc::clone(cell);
            canvas(move |bounds, _, _| cell.set(read(bounds)), |_, (), _, _| {})
                .absolute()
                .inset_0()
        };
        let path = note(&path_left, |bounds| bounds.left());
        let right = note(&right_width, |bounds| bounds.size.width);
        let bar = canvas(
            move |bounds, _, cx| {
                let need = path_left.get() - bounds.left() + least + right_width.get();
                let stepped = fit.update(cx, |fit, _| fit.measured(bounds.size.width, need));
                if stepped {
                    cx.defer(move |cx| fit.update(cx, |_, cx| cx.notify()));
                }
            },
            |_, (), _, _| {},
        )
        .absolute()
        // From the bar's edge, as `need` counts its left padding.
        .inset_0();
        (path, right, bar)
    }
}

/// The width of the panel's toggle, and of the sidebar's: Kit's medium icon
/// button, 2 rem (`button.rs`, `Size::Medium => size_8`), at
/// `design::CHROME`.
const TOGGLE_REMS: f32 = 2.;

/// The toggles' width in `window`.
fn toggle_width(window: &Window) -> Rems {
    rems(touch_size(rems(TOGGLE_REMS), window) / window.rem_size())
}

/// Where the top row of a phone's page starts, right of the button that
/// opens the sidebar, which the app draws over each page
/// (`app/over.rs`). `None` where the sidebar is beside the page.
pub(crate) fn page_row_start(window: &Window) -> Option<Rems> {
    (Room::of(window) == Room::Page).then(|| PANE_INSET + toggle_width(window))
}

/// How the bar's stand-ins for the hidden panel, its toggle and the window
/// buttons' room, show as the panel shows or hides.
#[derive(Clone, Copy, Debug)]
struct StandIn {
    /// Their opacity ([`crate::motion::Shown::stand_in`]).
    opacity: f32,
    /// How much of their room they take ([`crate::motion::Shown::room_kept`]), so the
    /// parts left of them slide with the panel's edge and never past it.
    kept: f32,
    /// The gap before the toggle: from the tools, or from the status mark.
    lead: Rems,
}

impl StandIn {
    fn new(tools: &[AnyElement], mark: Option<&AnyElement>, window: &Window, cx: &App) -> Self {
        let lead = match (tools.is_empty(), mark) {
            (false, _) => space::PART,
            (true, Some(_)) => space::SIBLING,
            (true, None) => Rems(0.),
        };
        // What the bar takes with the panel hidden, past its inset with
        // the panel shown.
        let caption = window_chrome::caption_room(window, cx).map_or(Rems(0.), |_| {
            space::SIBLING + rems(window_chrome::caption_room_rems(cx)) - PANE_INSET
        });
        let shown = PanelLayout::shown(window, cx);
        Self {
            opacity: shown.stand_in(),
            kept: shown.room_kept(lead + toggle_width(window) + caption),
            lead,
        }
    }
}

/// The ghost buttons at the bar's right end, `tools` and, while the panel is
/// hidden, its toggle: one cluster, [`space::PART`] apart. `None` when it
/// would be empty, so it takes no gap. As the panel shows or hides, the
/// toggle fades and takes its room by degrees ([`StandIn`]).
fn tool_cluster(
    tools: Vec<AnyElement>,
    stand_in: StandIn,
    window: &Window,
    cx: &App,
) -> Option<impl IntoElement> {
    let StandIn {
        opacity,
        kept,
        lead,
    } = stand_in;
    if tools.is_empty() && kept == 0. {
        return None;
    }
    let only_toggle = tools.is_empty();
    let toggle = (kept > 0.).then(|| {
        let toggle = right_panel::toggle_button(window, cx);
        if kept >= 1. && opacity >= 1. {
            return toggle.into_any_element();
        }
        div()
            .flex_shrink_0()
            .overflow_hidden()
            .w(toggle_width(window) * kept)
            .when(!only_toggle, |room| room.ml(-lead * (1. - kept)))
            .opacity(opacity)
            .child(toggle)
            .into_any_element()
    });
    let cluster = h_flex()
        .flex_shrink_0()
        .gap(space::PART)
        .when(only_toggle, |cluster| cluster.ml(-lead * (1. - kept)))
        .children(tools)
        // At the window's right edge while the panel is hidden, where the
        // window buttons' room takes the place of the inset.
        .children(toggle);
    Some(cluster)
}

/// The end of the bar's `right` parts: the window buttons' room while the
/// panel is hidden, where the app draws the title bar on Windows, else the
/// inset. As the panel shows or hides, the room gives way to the inset by
/// degrees, as the toggle does ([`StandIn`]).
fn caption_room(right: Div, stand_in: StandIn, window: &Window, cx: &App) -> Div {
    let kept = stand_in.kept;
    match window_chrome::caption_room(window, cx) {
        Some(room) if kept >= 1. => right.child(room),
        Some(room) if kept > 0. => right.pr(PANE_INSET * (1. - kept)).child(
            room.w(rems(window_chrome::caption_room_rems(cx) * kept))
                .ml(-space::SIBLING * (1. - kept)),
        ),
        _ => right.pr(PANE_INSET),
    }
}

/// The button that goes back to the session titled `title`, which `go`
/// shows: a command of the band, at its inset, as the sidebar's are.
fn back_button(title: &SharedString, go: Go) -> Button {
    let label = SharedString::from(format!("Back to {title}"));
    Button::new("title-back")
        .ghost()
        .with_size(CHROME)
        .icon(Lucide::ArrowLeft)
        .accessibility_label(label.clone())
        .tooltip_with_action(label, &GoBack, Some("RhoApp"))
        .on_click(move |_, window, cx| go(window, cx))
}

/// What a click on the bar's projects does.
#[derive(Clone, Copy)]
enum ProjectClick {
    /// Starts a session in the first.
    NewSession,
    /// Changes a draft's projects.
    Change,
}

/// The projects at the head of the bar, with their card: the same text
/// with or without a click, so the bar reads alike in every pane; with one,
/// a link, as the steps after it are.
fn project_step(
    stack: ProjectStack,
    names: SharedString,
    keeps: &Keeps,
    body: Body,
    line: IconLine,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let (muted, foreground) = (theme.muted_foreground, theme.foreground);
    let step = h_flex()
        .min_w_0()
        .gap(space::SIBLING)
        .text_color(muted)
        .child(stack)
        .child(
            div()
                .id("title-project-names")
                .on_icon_line(line)
                .min_w(keeps.names)
                .truncate()
                .child(names.clone())
                .test_support()
                .aria_label(names),
        );
    let step = match body.click.clone() {
        Some((click, go)) => step
            .id("title-project")
            .test_support()
            .aria_label(match click {
                ProjectClick::NewSession => {
                    format!("New session in {}", body.facts[0].short_name)
                }
                ProjectClick::Change => "Change project".to_owned(),
            })
            .touch_area(window)
            .cursor_pointer()
            .hover(move |style| style.text_color(foreground))
            // A finger can't hover: its tap opens the card, which offers
            // what a click does.
            .on_click(move |_, window, cx| {
                if !window.last_input_was_touch() {
                    go(window, cx);
                }
            })
            .into_any_element(),
        None => step.into_any_element(),
    };
    body.wrap(step, window, cx)
}

/// `text` in `line`, cut with an ellipsis where there is no room for all
/// of it, and whole in a tooltip.
pub(crate) fn whole_on_hover(line: Stateful<Div>, text: SharedString) -> Stateful<Div> {
    let whole = text.clone();
    line.min_w_0()
        .truncate()
        .tooltip(move |window, cx| Tooltip::new(whole.clone()).build(window, cx))
        .child(text)
}

impl Project {
    /// Its badges overlapped, and the stub of its names after them.
    fn least(&self, keeps: &Keeps, window: &Window) -> Pixels {
        let badges = project_stack::stacked_width(self.facts.len(), rems(BADGE_REMS));
        (badges + space::SIBLING).to_pixels(window.rem_size()) + keeps.names
    }
}

/// How wide the project names, the bot's name and the title stay when they
/// give way.
#[derive(Default)]
struct Keeps {
    names: Pixels,
    bot: Pixels,
    title: Pixels,
}

/// How wide a line of the bar's text in `weight` stays when it gives way:
/// about its first `chars` characters and an ellipsis (GPUI's cut ignores
/// kerning, so it may show one fewer), or all of it where that is no wider.
/// Measured, as the font is the user's choice; GPUI keeps the last frame's
/// lines, so one like it shapes nothing anew.
fn keeps(text: &str, chars: usize, weight: FontWeight, window: &Window) -> Pixels {
    let width = |text: &str| {
        let mut style = window.text_style();
        style.font_weight = weight;
        design::runs_width(text, &[style.to_run(text.len())], rems(1.), window)
    };
    let whole = width(text);
    match text.char_indices().nth(chars) {
        Some((end, _)) => whole.min(width(&format!("{}…", &text[..end]))),
        None => whole,
    }
}

/// `label` cut to [`PARENT_CHARS`] characters, the last an ellipsis, at a
/// word's end when one is near.
fn shorten(label: &SharedString) -> SharedString {
    if label.chars().count() <= PARENT_CHARS {
        return label.clone();
    }
    let cut: String = label.chars().take(PARENT_CHARS - 1).collect();
    let cut = match cut.rfind(' ') {
        Some(space) if space > cut.len() * 2 / 3 => &cut[..space],
        _ => cut.as_str(),
    };
    format!("{}…", cut.trim_end()).into()
}

#[cfg(test)]
mod tests {
    use super::{shorten, PARENT_CHARS};

    #[test]
    fn long_steps_are_cut_at_a_word() {
        let short = "Fix the parser".into();
        assert_eq!(shorten(&short), short);
        let cut = shorten(&"Add SSH Remote Daemon Support for Many Machines".into());
        assert_eq!(cut.as_ref(), "Add SSH Remote Daemon Support…");
        assert!(cut.chars().count() <= PARENT_CHARS);
        let word = shorten(&"Supercalifragilisticexpialidocious-and-then-some".into());
        assert_eq!(word.chars().count(), PARENT_CHARS);
    }
}
