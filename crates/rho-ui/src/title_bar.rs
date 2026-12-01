//! The bar across the top of the main pane: the session's projects, then
//! the path to what the pane shows, each step nested under the one before
//! it, as `rho-ui / Fix the parser / Read the parser` for a subagent's
//! session under the session that started it. A session in several
//! projects heads it with their badges stacked and their names together,
//! as `rho-ui + rho` (see [`crate::project_stack`]). The project can start
//! a new session in it, a button beside it opens the repository's web
//! page, and every step but the last links back to it; controls for what
//! the pane shows sit at the right, and at the right edge, while the right
//! panel is hidden, the toggle that shows it.
//!
//! Short of room, the bar's text gives way first, each part cut with an
//! ellipsis and whole in a tooltip; the PR pill and the controls keep
//! whole. Narrower still, its parts give way in steps (see [`fit`]).
//!
//! Kit's `Breadcrumb` separates its items with chevrons and gives UI tests
//! no way to find them; this bar uses slashes, and tests find each step.

use std::{cell::Cell, rc::Rc};

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    tag::Tag,
    tooltip::Tooltip,
    ActiveTheme as _, Icon, IconName, Sizable as _, StyledExt as _, Theme,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    canvas, div, rems, AnyElement, App, Bounds, Div, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, RenderOnce, SharedString, Stateful,
    StatefulInteractiveElement as _, Styled as _, Window,
};

use crate::{
    design::{pill, space, IconLine, OnIconLine as _, Pill as _, PANE_INSET, TOOL},
    machines::MachineTag,
    project_stack::{self, Naming, ProjectStack},
    repo,
    right_panel::{self, PanelLayout},
    window_chrome::{self, DragArea, MovesWindow as _},
    workspaces::Workspace,
};

mod fit;

pub(crate) use fit::{Step, TitleFit};

/// The height of the window's top row, in rems: this bar, and the
/// sidebar's top row beside it, so the two line up and grow with the UI
/// scale. 44px at the default scale.
pub(crate) const TOP_ROW_REMS: f32 = 2.75;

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

/// The least room the path keeps before the bar gives up a part: two
/// stacked badges (34 px, measured), their gap and the first characters of
/// the names ("kuka…", about 38 px). 80 px at the default scale.
const PATH_LEAST_REMS: f32 = 5.;

/// Shows what a step links to.
type Go = Box<dyn Fn(&mut Window, &mut App)>;

/// The title bar of one pane. Build it with [`TitleBar::new`], add the
/// steps above the title with [`TitleBar::parent`], outermost first.
#[derive(IntoElement)]
pub(crate) struct TitleBar {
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
/// title with its machine.
struct Path {
    /// The projects' badges and names; `None` while the pane names none,
    /// as a lead's before it has any.
    project: Option<Project>,
    /// The repository's web page, from its origin remote.
    repo_page: Option<String>,
    /// What a click on the project does; without it, the project is text.
    on_project: Option<Go>,
    /// The steps between the project and the title, each with what a click
    /// shows.
    parents: Vec<(SharedString, Go)>,
    title: SharedString,
    /// The machine the session runs on, after the title, when it isn't
    /// this one.
    machine: Option<MachineTag>,
}

/// The projects at the head of the bar.
struct Project {
    stack: ProjectStack,
    names: SharedString,
    /// The first project's name: the one a new session starts in.
    first: SharedString,
}

impl TitleBar {
    /// A bar reading `projects / title`, or `title` alone with no
    /// `projects`. The repository button opens the first project's page.
    pub(crate) fn new(projects: &[&Workspace], title: impl Into<SharedString>) -> Self {
        let first = projects.first();
        Self {
            path: Path {
                project: first.map(|first| Project {
                    stack: ProjectStack::new("title-projects", projects, rems(BADGE_REMS)),
                    names: project_stack::names(projects, Naming::Short),
                    first: first.short_name.clone(),
                }),
                repo_page: first
                    .and_then(|first| first.origin())
                    .and_then(repo::web_url),
                on_project: None,
                parents: Vec::new(),
                title: title.into(),
                machine: None,
            },
            mark: None,
            tools: Vec::new(),
            fit: None,
        }
    }

    /// Makes the project a link that starts a new session in it, which `go`
    /// does.
    pub(crate) fn on_project(mut self, go: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.path.on_project = Some(Box::new(go));
        self
    }

    /// Adds a step above the title, after those added before it; a click on
    /// it calls `go`.
    pub(crate) fn parent(
        mut self,
        label: impl Into<SharedString>,
        go: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        self.path.parents.push((label.into(), Box::new(go)));
        self
    }

    /// Names the machine the session runs on after the title.
    pub(crate) fn machine(mut self, machine: Option<MachineTag>) -> Self {
        self.path.machine = machine;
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
            path,
            mark,
            tools,
            fit,
        } = self;
        let step = fit.as_ref().map_or(Step::Whole, |fit| fit.read(cx).step());
        let (path_probe, right_probe, bar_probe) = match fit {
            Some(fit) => {
                let (path, right, bar) = Probes::new(fit, window).canvases();
                (Some(path), Some(right), Some(bar))
            }
            None => (None, None, None),
        };
        // The parts that never shrink: they keep their width past the
        // bar's edge, so the probe reads what they need.
        let right = h_flex()
            .relative()
            .flex_shrink_0()
            .gap(space::SIBLING)
            .children(mark)
            .children(tool_cluster(tools, cx))
            .map(|right| match window_chrome::caption_room(window, cx) {
                Some(room) if !PanelLayout::get(cx) => right.child(room),
                _ => right.pr(PANE_INSET),
            })
            .children(right_probe);
        h_flex()
            .id("title-bar")
            .test_support()
            .relative()
            .flex_shrink_0()
            // Its parts give way before they reach its edge, but never
            // draw into the right panel beside it, whatever their sizes.
            .overflow_hidden()
            .h(rems(TOP_ROW_REMS))
            .gap(space::SIBLING)
            .pl_4()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(path.render(step, window, cx).children(path_probe))
            .child(right)
            // Last, so it reads what the other probes measured first.
            .children(bar_probe)
    }
}

impl Path {
    /// The path, taking the bar's room up to the mark: only the room, to
    /// move the window by, where `step` doesn't show it.
    fn render(self, step: Step, window: &mut Window, cx: &mut App) -> Div {
        let shown = step.shows_path();
        let Self {
            project,
            repo_page,
            on_project,
            parents,
            title,
            machine,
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
        let parents = parents
            .into_iter()
            .enumerate()
            .flat_map(|(ix, (label, go))| {
                let step = div()
                    .id(SharedString::from(format!("title-parent-{ix}")))
                    .test_support()
                    .aria_label(label.clone())
                    .min_w_0()
                    .truncate()
                    .on_icon_line(line)
                    .text_color(muted)
                    .cursor_pointer()
                    .hover(move |style| style.text_color(foreground))
                    .on_click(move |_, window, cx| go(window, cx))
                    .child(shorten(&label));
                [step.into_any_element(), slash().into_any_element()]
            });
        let project = project.map(|project| project_step(project, on_project, line, cx));
        let has_project = project.is_some();
        let repo_page = repo_page.map(|url| {
            Button::new("title-repo")
                .ghost()
                .with_size(TOOL)
                .icon(IconName::ExternalLink)
                .tooltip(format!("Open {url}"))
                .on_click(move |_, _, cx| cx.open_url(&url))
        });
        h_flex()
            .relative()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .h_full()
            .gap_3()
            .when(has_project && shown, |bar| {
                bar.child(
                    h_flex()
                        .min_w_0()
                        .gap_1()
                        .children(project)
                        .children(repo_page),
                )
                .child(slash())
            })
            .when(shown, |bar| bar.children(parents))
            // Takes the bar's room up to the controls, so all of it moves
            // the window where the app draws the title bar. Short of room,
            // it gives way with the project names, each by its share of
            // their length, down to the machine's icon.
            .child(
                div()
                    .id("session-title")
                    .test_support()
                    .aria_label(title.clone())
                    .flex_auto()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .items_center()
                    .gap_2()
                    .font_medium()
                    .moves_window(DragArea::SessionTitle, window, cx)
                    .when(shown, |row| {
                        let text = div().id("title-text").on_icon_line(line);
                        row.child(whole_on_hover(text, title).test_support())
                            .children(machine.map(|tag| machine_tag(tag, cx.theme())))
                    }),
            )
    }
}

/// What measures the bar into its [`TitleFit`] each frame, as it is laid
/// out: where the path starts, how wide the parts right of it are, and
/// how wide the bar is.
struct Probes {
    fit: Entity<TitleFit>,
    /// The path's least room and the gap after it.
    least: Pixels,
    path_left: Rc<Cell<Pixels>>,
    right_width: Rc<Cell<Pixels>>,
}

impl Probes {
    fn new(fit: Entity<TitleFit>, window: &Window) -> Self {
        let rem = window.rem_size();
        Self {
            fit,
            least: rems(PATH_LEAST_REMS).to_pixels(rem) + space::SIBLING.to_pixels(rem),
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
                .size_full()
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
        .size_full();
        (path, right, bar)
    }
}

/// The ghost buttons at the bar's right end, `tools` and, while the panel is
/// hidden, its toggle: one cluster, [`space::PART`] apart. `None` when it
/// would be empty, so it takes no gap.
fn tool_cluster(tools: Vec<AnyElement>, cx: &App) -> Option<impl IntoElement> {
    let panel_shown = PanelLayout::get(cx);
    if tools.is_empty() && panel_shown {
        return None;
    }
    let cluster = h_flex()
        .flex_shrink_0()
        .gap(space::PART)
        .children(tools)
        // At the window's right edge while the panel is hidden, where the
        // window buttons' room takes the place of the inset.
        .when(!panel_shown, |tools| {
            tools.child(right_panel::toggle_button(cx))
        });
    Some(cluster)
}

/// The projects at the head of the bar: the same text with or without a
/// click, so the bar reads alike in every pane; with `go`, a link that
/// starts a session in the first, as the steps after it are.
fn project_step(project: Project, go: Option<Go>, line: IconLine, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let (muted, foreground) = (theme.muted_foreground, theme.foreground);
    let Project {
        stack,
        names,
        first,
    } = project;
    let step = h_flex()
        .min_w_0()
        .gap_2()
        .text_color(muted)
        .child(stack)
        .child(
            whole_on_hover(
                div().id("title-project-names").on_icon_line(line),
                names.clone(),
            )
            .test_support()
            .aria_label(names),
        );
    match go {
        Some(go) => step
            .id("title-project")
            .test_support()
            .aria_label(format!("New session in {first}"))
            .cursor_pointer()
            .hover(move |style| style.text_color(foreground))
            .on_click(move |_, window, cx| go(window, cx))
            .into_any_element(),
        None => step.into_any_element(),
    }
}

/// The most the machine's label takes after the title, so the title keeps
/// the bar: about 25 characters, an ssh host such as
/// `me@node0.example.edu` with room to spare, at 0.39 rem a character in
/// the pill's text (measured: "Workstation", 68.5 px at a 16 px rem).
const MACHINE_LABEL_REMS: f32 = 10.;

/// The tag after the title naming the session's machine, by icon and label.
fn machine_tag(MachineTag { label, icon }: MachineTag, theme: &Theme) -> impl IntoElement {
    Tag::secondary()
        .pill(theme)
        .min_w_0()
        .overflow_hidden()
        .child(
            h_flex()
                .id("title-machine")
                .test_support()
                .min_w_0()
                .aria_label(format!("On {label}"))
                .tooltip({
                    let whole = SharedString::from(format!("On {label}"));
                    move |window, cx| Tooltip::new(whole.clone()).build(window, cx)
                })
                .gap(pill::GAP)
                .child(Icon::new(icon).with_size(pill::ICON).flex_shrink_0())
                .child(
                    div()
                        .min_w_0()
                        .max_w(rems(MACHINE_LABEL_REMS))
                        .truncate()
                        .child(label),
                ),
        )
}

/// `text` in `line`, cut with an ellipsis where the bar has no room for
/// all of it, and whole in a tooltip.
fn whole_on_hover(line: Stateful<Div>, text: SharedString) -> Stateful<Div> {
    let whole = text.clone();
    line.min_w_0()
        .truncate()
        .tooltip(move |window, cx| Tooltip::new(whole.clone()).build(window, cx))
        .child(text)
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
