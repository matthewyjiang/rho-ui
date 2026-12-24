//! The directories a session's tools reach besides its workspace, behind
//! an item of the title bar's ⋯ menu. The item counts them and opens
//! their list under the menu's button, with the user's projects not
//! reached yet (see [`Projects`]) and a box for any other: an absolute or
//! `~/` path, by the rules of the machine.
//!
//! Each add goes to the daemon, which saves it with the session and sends
//! every client that follows it the session's options, which hold the
//! list ([`rho_ui_core::Session::added_dirs`]), so this shows what the
//! daemon says. An add sent while a turn runs waits for the turn to end,
//! as a settings change does. rho has no call that takes one out. A view
//! not given the user's projects, as a subagent's or a side chat's, only
//! lists them. A lead's draft picks its lead's first ones in its project
//! picker instead (see [`crate::draft`]).
//!
//! A lead works in other folders than its own, the repositories it starts
//! sessions in, so a lead's are worded as projects ([`Kind`]).

use std::path::{Path, PathBuf};

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputEvent, InputState},
    list::ListItem,
    popover::Popover,
    scroll::ScrollableElement as _,
    v_flex, ActiveTheme as _, Disableable as _, Selectable, Sizable as _, StyledExt as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, rems, Anchor, AnyElement, App, AppContext as _, Context, Entity, Focusable as _,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, RenderOnce, SharedString,
    StatefulInteractiveElement as _, Styled, Subscription, WeakEntity, Window,
};
use rho_ui_core::{Daemon, Kind, Session, SessionId};

use crate::{
    design::{space, FIELD},
    folders::Typed,
    machines::{MachineId, Place},
    project_picker::{project_row, ROW_REMS},
    project_stack::session_projects,
    projects::Projects,
    workspaces::{Workspace, WorkspaceRef, Workspaces},
};

/// Rows each list, the directories and the projects offered, shows before
/// it scrolls: as many as the project picker, so each list stays about
/// the picker's list's height.
const MAX_ROWS: f32 = 5.;

/// Whether the user can add a directory to a session.
#[derive(Clone)]
pub(crate) enum DirsAccess {
    /// A view given the user's projects, these, which it offers to add.
    Add(Entity<Projects>),
    /// Any other view, as a subagent's, which only its run changes, or a
    /// side chat's: it only lists them.
    ListOnly,
}

/// Where an add goes: to the daemon, which sends back the session's list.
/// The session works in `workspace`.
struct Target {
    daemon: Daemon,
    session: SessionId,
    workspace: WorkspaceRef,
}

/// Where an add came from: the box, which empties once the add is taken,
/// or the list of projects.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Source {
    Typed,
    Project,
}

/// One session's added directories, and the box that adds one.
pub(crate) struct AddedDirs {
    target: Target,
    /// The machine the directories are on.
    machine: MachineId,
    /// Where the machine's home is, which `~` stands for, and what each
    /// project is called.
    workspaces: Entity<Workspaces>,
    /// As the session last listed them.
    dirs: Vec<PathBuf>,
    /// Each of `dirs`' index into `workspaces`, which names its project.
    indices: Vec<usize>,
    /// How they are worded.
    kind: Kind,
    /// `None` in a view that only lists them; see [`DirsAccess`].
    form: Option<AddForm>,
    /// Why the session's runtime can't reach another directory, as the
    /// daemon says: the list shows it in place of the form.
    refused: Option<SharedString>,
    /// Whether the ⋯ menu's item asked for the list since it was last
    /// drawn ([`Self::show`]). The popover keeps whether it is open itself,
    /// so it closes on Escape or a click outside, and comes back closed
    /// after the title bar wasn't drawn.
    show_asked: bool,
}

/// The projects and the box that add a directory.
struct AddForm {
    input: Entity<InputState>,
    /// Why the last add failed.
    error: Option<SharedString>,
    /// An add is on its way to the daemon.
    adding: bool,
    /// The user's projects, the ones offered among them.
    projects: Entity<Projects>,
    /// The projects offered, by index into the workspaces, in the project
    /// picker's order; see [`to_offer`].
    offered: Vec<usize>,
    _subscriptions: [Subscription; 3],
}

impl AddForm {
    fn new(
        projects: Entity<Projects>,
        workspaces: &Entity<Workspaces>,
        window: &mut Window,
        cx: &mut Context<'_, AddedDirs>,
    ) -> Self {
        let input = cx
            .new(|cx| InputState::new(window, cx).placeholder("Add a directory: /path or ~/path"));
        let subscriptions = [
            cx.subscribe_in(
                &input,
                window,
                |this: &mut AddedDirs, _, event: &InputEvent, window, cx| match event {
                    InputEvent::PressEnter { .. } => this.add_typed(window, cx),
                    InputEvent::Change => {
                        if let Some(form) = &mut this.form {
                            form.error = None;
                        }
                        cx.notify();
                    }
                    _ => {}
                },
            ),
            // A project added, removed, or found in a clone folder.
            cx.observe(&projects, |this, _, cx| this.refresh_offer(cx)),
            // A project's name, read from its repository, or its last use;
            // or the repository the session's workspace is in.
            cx.observe(workspaces, |this, _, cx| {
                this.refresh_offer(cx);
                cx.notify();
            }),
        ];
        Self {
            input,
            error: None,
            adding: false,
            projects,
            offered: Vec::new(),
            _subscriptions: subscriptions,
        }
    }
}

impl AddedDirs {
    /// Whether the box is empty, with no add on its way and none that
    /// failed.
    pub(crate) fn is_untouched(&self, cx: &App) -> bool {
        self.form.as_ref().is_none_or(|form| {
            form.input.read(cx).value().is_empty() && !form.adding && form.error.is_none()
        })
    }

    /// The added directories of `session`, which works in `workspace`,
    /// worded for `kind` until [`Self::set_kind`].
    pub(crate) fn of_session(
        daemon: &Daemon,
        session: &Session,
        workspace: &WorkspaceRef,
        access: DirsAccess,
        kind: Kind,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<Self> {
        let machine = workspace.read(cx).machine().clone();
        let workspaces = workspace.table().clone();
        let target = Target {
            daemon: daemon.clone(),
            session: session.id().clone(),
            workspace: workspace.clone(),
        };
        let dirs = session.added_dirs().to_vec();
        cx.new(|cx| {
            let form = match access {
                DirsAccess::Add(projects) => Some(AddForm::new(projects, &workspaces, window, cx)),
                DirsAccess::ListOnly => None,
            };
            Self::with_form(target, machine, workspaces, dirs, kind, form, cx)
        })
    }

    /// The control, with the projects `form` offers listed.
    fn with_form(
        target: Target,
        machine: MachineId,
        workspaces: Entity<Workspaces>,
        dirs: Vec<PathBuf>,
        kind: Kind,
        form: Option<AddForm>,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        let mut this = Self {
            target,
            machine,
            workspaces,
            dirs,
            indices: Vec::new(),
            kind,
            form,
            refused: None,
            show_asked: false,
        };
        this.reindex(cx);
        this.refresh_offer(cx);
        this
    }

    /// What the title bar's ⋯ menu calls them: "2 projects" for a
    /// lead, "2 directories" for a session; `None` for a view that lists
    /// none and can't add one, which has nothing to show.
    pub(crate) fn menu_label(&self) -> Option<String> {
        if !self.shows() {
            return None;
        }
        let count = self.dirs.len();
        Some(match (self.kind, count) {
            (Kind::Session, 0) => "Add directories".to_owned(),
            (Kind::Session, 1) => "1 directory".to_owned(),
            (Kind::Session, n) => format!("{n} directories"),
            (Kind::Lead, 0) => "Add projects".to_owned(),
            (Kind::Lead, 1) => "1 project".to_owned(),
            (Kind::Lead, n) => format!("{n} projects"),
        })
    }

    /// Whether there is anything to show: a view that only lists them,
    /// with none, has nothing.
    fn shows(&self) -> bool {
        self.form.is_some() || !self.dirs.is_empty()
    }

    /// Shows the list, as the ⋯ menu's item asks.
    pub(crate) fn show(&mut self, cx: &mut Context<'_, Self>) {
        self.show_asked = true;
        cx.notify();
    }

    /// The directories, by their index into the workspaces.
    pub(crate) fn indices(&self) -> &[usize] {
        &self.indices
    }

    /// The projects the session works in, by [`session_projects`], with
    /// `own`, the session's workspace, by its index into the workspaces;
    /// `projects` are the user's.
    pub(crate) fn projects<'a>(
        &self,
        own: usize,
        projects: Option<&Projects>,
        cx: &'a App,
    ) -> Vec<&'a Workspace> {
        let workspaces = self.workspaces.read(cx);
        session_projects(
            self.kind,
            Some(workspaces.get(own)),
            self.indices.iter().map(|&ix| workspaces.get(ix)),
            projects,
        )
    }

    /// Finds each directory's workspace, adding those not in the table, so
    /// its project can be named.
    fn reindex(&mut self, cx: &mut Context<'_, Self>) {
        let (machine, dirs) = (&self.machine, &self.dirs);
        self.indices = self
            .workspaces
            .update(cx, |workspaces, cx| workspaces.index_all(machine, dirs, cx));
    }

    /// Lists `dirs`, and redraws.
    fn set_dirs(&mut self, dirs: Vec<PathBuf>, cx: &mut Context<'_, Self>) {
        self.dirs = dirs;
        self.reindex(cx);
        self.refresh_offer(cx);
        cx.notify();
    }

    /// Sends a session's adds to `new` from now on, as once its machine
    /// connected again.
    pub(crate) fn set_daemon(&mut self, daemon: Daemon) {
        self.target.daemon = daemon;
    }

    /// Shows `dirs`, the session's list as the daemon last sent it.
    pub(crate) fn sync(&mut self, dirs: &[PathBuf], cx: &mut Context<'_, Self>) {
        if self.dirs != dirs {
            self.set_dirs(dirs.to_vec(), cx);
        }
    }

    /// Words them for `kind`, as the session's kind becomes known.
    pub(crate) fn set_kind(&mut self, kind: Kind, cx: &mut Context<'_, Self>) {
        if self.kind != kind {
            self.kind = kind;
            cx.notify();
        }
    }

    /// Says why the session's runtime can't reach another directory, from
    /// its engine; `None` when it can.
    pub(crate) fn set_refused(
        &mut self,
        refused: Option<SharedString>,
        cx: &mut Context<'_, Self>,
    ) {
        if self.refused != refused {
            self.refused = refused;
            cx.notify();
        }
    }

    /// Lists again the projects to offer, as the user's projects, the
    /// directories, or the session's workspace change.
    fn refresh_offer(&mut self, cx: &mut Context<'_, Self>) {
        let Some(form) = &mut self.form else {
            return;
        };
        let mut reached = self.dirs.clone();
        // Its directory, and the project it is in, as a worktree is.
        let workspace = self.target.workspace.read(cx);
        reached.push(workspace.cwd().to_path_buf());
        reached.push(workspace.root_path().to_path_buf());
        let roots = to_offer(form.projects.read(cx).roots(), &self.machine, &reached);
        let offered = self.workspaces.update(cx, |workspaces, cx| {
            let mut offered: Vec<usize> = roots
                .iter()
                .map(|root| workspaces.index(root, cx))
                .collect();
            workspaces.sort_by_use(&mut offered);
            offered
        });
        if form.offered != offered {
            form.offered = offered;
            cx.notify();
        }
    }

    /// Adds the typed path, or says why it isn't one.
    fn add_typed(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(form) = &mut self.form else {
            return;
        };
        let text = form.input.read(cx).value().trim().to_owned();
        if form.adding || text.is_empty() {
            return;
        }
        let home = self.workspaces.read(cx).home(&self.machine);
        let Some(typed) = Typed::parse(
            &text,
            home.as_deref(),
            self.workspaces.read(cx).path_style(&self.machine),
        ) else {
            form.error = Some("Type an absolute path, or one under ~/".into());
            cx.notify();
            return;
        };
        self.add(typed.path, Source::Typed, window, cx);
    }

    /// Adds `path`: sends it to the daemon, unless an add is on its way
    /// already.
    fn add(
        &mut self,
        path: PathBuf,
        source: Source,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(form) = &mut self.form else {
            return;
        };
        let (daemon, session) = (self.target.daemon.clone(), self.target.session.clone());
        if form.adding {
            return;
        }
        form.adding = true;
        form.error = None;
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let result = daemon.add_directory(&session, &path).await;
            let _ = this.update_in(cx, |this, window, cx| {
                let Some(form) = &mut this.form else {
                    return;
                };
                form.adding = false;
                match result {
                    // The list itself comes with the session's options.
                    Ok(()) if source == Source::Typed => form
                        .input
                        .update(cx, |input, cx| input.set_value("", window, cx)),
                    Ok(()) => {}
                    Err(error) => form.error = Some(error.to_string().into()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The popover's list, projects and box, read from `this` as it is now.
    fn render_content(this: &WeakEntity<Self>, cx: &App) -> AnyElement {
        let Some(this_entity) = this.upgrade() else {
            return div().into_any_element();
        };
        let dirs = this_entity.read(cx);
        v_flex()
            .w(rems(26.))
            .gap(space::SIBLING)
            .child(section(heading(dirs.kind), dirs.render_listed(cx), cx))
            .when_some(dirs.refused.clone(), |content, why| {
                content.child(
                    div()
                        .id("added-dirs-refused")
                        .test_support()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(why),
                )
            })
            .when_some(
                dirs.form.as_ref().filter(|_| dirs.refused.is_none()),
                |content, form| {
                    content
                        .children(dirs.render_offer(this, form, cx))
                        .child(render_box(this, form))
                        .when_some(form.error.clone(), |content, why| {
                            content.child(
                                div()
                                    .id("added-dirs-error")
                                    .test_support()
                                    .text_xs()
                                    .text_color(cx.theme().danger)
                                    .child(why),
                            )
                        })
                },
            )
            .into_any_element()
    }

    /// The directories listed, each as the projects offered under them
    /// are. rho can't take one out of a session, so they take no click.
    fn render_listed(&self, cx: &App) -> impl IntoElement {
        let workspaces = self.workspaces.read(cx);
        div().id("added-dirs-list").test_support().child(
            v_flex()
                .max_h(rems(ROW_REMS * MAX_ROWS))
                .overflow_y_scrollbar()
                .when(self.indices.is_empty(), |list| {
                    list.child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child(empty_text(self.kind)),
                    )
                })
                .children(self.indices.iter().enumerate().map(|(n, &ix)| {
                    let workspace = workspaces.get(ix);
                    row_inset(
                        div()
                            .id(SharedString::from(format!("added-dir-{n}")))
                            // Two folders of one repository share its name.
                            .aria_label(format!("{}, {}", workspace.name, workspace.path))
                            .test_support(),
                    )
                    .child(project_row(workspace, cx))
                })),
        )
    }

    /// The projects `form` offers, each added with a click, as the project
    /// picker draws them; nothing when none is left to offer.
    fn render_offer(
        &self,
        this: &WeakEntity<Self>,
        form: &AddForm,
        cx: &App,
    ) -> Option<impl IntoElement> {
        if form.offered.is_empty() {
            return None;
        }
        let workspaces = self.workspaces.read(cx);
        let rows = form.offered.iter().enumerate().map(|(n, &ix)| {
            let workspace = workspaces.get(ix);
            let (this, path) = (this.clone(), workspace.cwd().to_path_buf());
            row_inset(ListItem::new(SharedString::from(format!(
                "add-project-{n}"
            ))))
            .accessibility_label(format!("Add {}", workspace.name))
            .rounded(cx.theme().radius)
            .disabled(form.adding)
            .on_click(move |_, window, cx| {
                let path = path.clone();
                let _ = this.update(cx, |this, cx| {
                    this.add(path, Source::Project, window, cx);
                });
            })
            .child(project_row(workspace, cx))
        });
        Some(section(
            "Your projects",
            div().id("add-projects-list").test_support().child(
                v_flex()
                    .max_h(rems(ROW_REMS * MAX_ROWS))
                    .overflow_y_scrollbar()
                    .children(rows),
            ),
            cx,
        ))
    }
}

/// The heading over the directories listed.
fn heading(kind: Kind) -> &'static str {
    match kind {
        Kind::Session => "Directories beside the workspace",
        Kind::Lead => "Projects this lead works in",
    }
}

/// What the list says with none.
fn empty_text(_: Kind) -> &'static str {
    "None yet."
}

/// A part of the popover: a small heading over `body`.
fn section(heading: &'static str, body: impl IntoElement, cx: &App) -> impl IntoElement {
    v_flex()
        .gap(space::PART)
        .child(
            div()
                .text_xs()
                .font_semibold()
                .text_color(cx.theme().muted_foreground)
                .child(heading),
        )
        .child(body)
}

/// A project's row frame, listed or offered: a list row's `py_1`, which
/// [`ROW_REMS`] was measured with, and a narrower `px` than Kit's, so a
/// row that takes no click lines up with one that does.
fn row_inset<E: Styled>(row: E) -> E {
    row.px(space::SIBLING).py(space::PART)
}

/// The box that takes a path, and its Add button.
fn render_box(this: &WeakEntity<AddedDirs>, form: &AddForm) -> impl IntoElement {
    let add = this.clone();
    h_flex()
        .gap(space::SIBLING)
        .child(
            div()
                .id("added-dirs-input")
                .test_support()
                .flex_1()
                .min_w_0()
                .child(Input::new(&form.input).with_size(FIELD)),
        )
        .child(
            Button::new("added-dirs-add")
                .primary()
                .with_size(FIELD)
                .label("Add")
                .loading(form.adding)
                // Loading alone doesn't mark it unavailable to assistive technology.
                .disabled(form.adding)
                .on_click(move |_, window, cx| {
                    let _ = add.update(cx, |this, cx| this.add_typed(window, cx));
                }),
        )
}

/// Whether `dir` holds `path`, folder by folder: `path` is `dir` or in
/// it, not merely named like it.
fn holds(dir: &Path, path: &Path) -> bool {
    path.starts_with(dir)
}

/// The projects of `known` on `machine` that no directory in `reached`
/// holds: those a session that reaches those could add.
fn to_offer<'a>(
    known: impl Iterator<Item = &'a Place>,
    machine: &MachineId,
    reached: &[PathBuf],
) -> Vec<Place> {
    known
        .filter(|root| {
            root.machine == *machine && !reached.iter().any(|dir| holds(dir, &root.path))
        })
        .cloned()
        .collect()
}

/// The point the list hangs from: the ⋯ button's bottom right corner,
/// where the title bar places this view. Kit's Popover takes only a
/// selectable trigger, and this one is never clicked: the menu opens it.
#[derive(IntoElement)]
struct HangPoint;

impl Selectable for HangPoint {
    fn selected(self, _: bool) -> Self {
        self
    }

    fn is_selected(&self) -> bool {
        false
    }
}

impl RenderOnce for HangPoint {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        div()
    }
}

impl Render for AddedDirs {
    fn render(&mut self, _: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        if !self.shows() {
            return div().into_any_element();
        }
        let this = cx.entity().downgrade();
        let focus = self.form.as_ref().map(|form| form.input.focus_handle(cx));
        let asked = std::mem::take(&mut self.show_asked);
        Popover::new("added-dirs")
            .anchor(Anchor::TopRight)
            .when(asked, |popover| popover.open(true))
            .when_some(focus, |popover, focus| popover.track_focus(&focus))
            .trigger(HangPoint)
            .content(move |_, _, cx| Self::render_content(&this, cx))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A session is offered its machine's projects that nothing it reaches
    /// holds: not its workspace, the project a worktree belongs to, an
    /// added directory, or a folder in one.
    #[test]
    fn projects_on_offer_are_those_the_session_does_not_reach() {
        let known = [
            Place::local("/w/app"),
            Place::local("/w/api"),
            Place::local("/w/lib"),
            Place::local("/w/lib/vendor"),
            Place::new(MachineId::remote("workstation"), "/w/web"),
            // Named like the workspace, but beside it.
            Place::local("/w/application"),
        ];
        // What each session reaches: its workspace, its project's root, and
        // its added directories, as `refresh_offer` gathers them.
        let table: [(&str, &[&str], &[&str]); 2] = [
            (
                "in its project",
                &["/w/app", "/w/app", "/w/lib"],
                &["/w/api", "/w/application"],
            ),
            (
                "in a worktree of /w/api",
                &["/rho/worktrees/api-1", "/w/api"],
                &["/w/app", "/w/lib", "/w/lib/vendor", "/w/application"],
            ),
        ];
        for (session, reached, expected) in table {
            let reached: Vec<PathBuf> = reached.iter().map(PathBuf::from).collect();
            let expected: Vec<Place> = expected.iter().copied().map(Place::local).collect();
            assert_eq!(
                to_offer(known.iter(), &MachineId::local(), &reached),
                expected,
                "{session}"
            );
        }
    }
}
