//! A session's extra folders: the directories its tools reach besides its
//! workspace, behind an item of the title bar's ⋯ menu, which opens them
//! under the menu's button. Each has a × that takes it out, and below them
//! are the user's projects not reached yet (see [`Projects`]), with a filter,
//! each added with a click, and Browse…, which adds any other folder from
//! the folder chooser ([`folder_chooser`]).
//!
//! Each change goes to the daemon, which saves it with the session and sends
//! every client that follows it the session's options, which hold the
//! list ([`rho_ui_core::Session::added_dirs`]), so this shows what the
//! daemon says. One sent while a turn runs waits for the turn to end,
//! as a settings change does: its row shows a spinner until then. A view
//! not given the user's projects, as a subagent's or a side chat's, only
//! lists them. A lead's draft picks its lead's first ones in its project
//! picker instead (see [`crate::draft`]).
//!
//! A lead works in other folders than its own, the repositories it starts
//! sessions in, so a lead's are called projects ([`Kind`]).

use std::path::{Path, PathBuf};

use gpui_kit::base::{PopoverState, TestSupportExt as _};
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputEvent, InputState},
    list::ListItem,
    popover::Popover,
    scroll::ScrollableElement as _,
    separator::Separator,
    v_flex, ActiveTheme as _, Disableable as _, Icon, IconName, Sizable as _, StyledExt as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, rems, Anchor, AnyElement, App, AppContext as _, Context, Div, ElementId, Entity,
    FocusHandle, Focusable as _, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled,
    Subscription, Window,
};
use rho_ui_core::{Daemon, Kind, Session, SessionId};

use crate::{
    badge::Badge,
    design::{problem_line, space, touch_size, Touch as _, FIELD, TOOL},
    folder_chooser::{self, Browse},
    hang_point::HangPoint,
    machines::{MachineId, Machines, Place},
    menus,
    project_stack::session_projects,
    projects::Projects,
    repo::folder_name,
    session_list::contains_ignore_case,
    workspaces::{tilde, Workspace, WorkspaceRef, Workspaces},
};

/// The popover's width: 416 px at a 16 px rem.
const WIDTH_REMS: f32 = 26.;
/// A row, a folder's or a project's: 36 px. A name too long for its line
/// wraps, and its row is taller.
const ROW_REMS: f32 = 2.25;
/// Rows each list shows before it scrolls. Half a row says there are more.
const MAX_ROWS: f32 = 7.5;
/// A row's badge or folder icon's box: 20 px, as in the project window.
const TILE_REMS: f32 = 1.25;
/// The side of what ends a row, its × or its +: 24 px, as [`TOOL`].
const END_REMS: f32 = 1.5;

/// Whether the user can add a directory to a session.
#[derive(Clone)]
pub(crate) enum DirsAccess {
    /// A view given the user's projects, which it offers to add, and the
    /// machines, one of which the folder chooser browses.
    Add(Entity<Projects>, Entity<Machines>),
    /// Any other view, as a subagent's, which only its run changes, or a
    /// side chat's: it only lists them.
    ListOnly,
}

/// Where a change goes: to the daemon, which sends back the session's list.
/// The session works in `workspace`.
struct Target {
    daemon: Daemon,
    session: SessionId,
    workspace: WorkspaceRef,
}

/// One session's added directories, and what adds one.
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
    /// drawn ([`Self::show`]), or a folder was just chosen. The popover keeps
    /// whether it is open itself, so it closes on Escape or a click outside,
    /// and comes back closed after the title bar wasn't drawn.
    show_asked: bool,
}

/// The projects offered, with their filter.
struct AddForm {
    filter: Entity<InputState>,
    /// Browse…'s, which has the keyboard where no filter shows.
    browse: FocusHandle,
    /// Why the last change failed.
    error: Option<SharedString>,
    /// The folders whose adding or removal is on its way to the daemon, by
    /// index into the workspaces.
    waiting: Vec<usize>,
    /// The user's projects, the ones offered among them.
    projects: Entity<Projects>,
    machines: Entity<Machines>,
    /// The projects offered, by index into the workspaces, in the project
    /// picker's order; see [`to_offer`].
    offered: Vec<usize>,
    _subscriptions: [Subscription; 3],
}

impl AddForm {
    fn new(
        projects: Entity<Projects>,
        machines: Entity<Machines>,
        workspaces: &Entity<Workspaces>,
        window: &mut Window,
        cx: &mut Context<'_, AddedDirs>,
    ) -> Self {
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder("Filter projects"));
        let subscriptions = [
            cx.subscribe_in(
                &filter,
                window,
                |this: &mut AddedDirs, _, event: &InputEvent, window, cx| match event {
                    InputEvent::PressEnter { .. } => this.add_first_match(window, cx),
                    InputEvent::Change => cx.notify(),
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
            filter,
            browse: cx.focus_handle().tab_stop(true),
            error: None,
            waiting: Vec::new(),
            projects,
            machines,
            offered: Vec::new(),
            _subscriptions: subscriptions,
        }
    }

    /// The projects offered whose name holds what is typed in the filter.
    fn matches<'a>(
        &'a self,
        workspaces: &'a Workspaces,
        cx: &App,
    ) -> impl Iterator<Item = usize> + 'a {
        let query = self.filter.read(cx).value();
        (self.offered.iter().copied())
            .filter(move |&ix| contains_ignore_case(&workspaces.get(ix).name, query.trim()))
    }

    /// Whether `workspace` is one of the user's projects, not merely in one.
    fn is_project(&self, workspace: &Workspace, cx: &App) -> bool {
        (self.projects.read(cx).roots()).any(|root| root == workspace.place())
    }
}

impl AddedDirs {
    /// Whether no change is on its way, and none failed.
    pub(crate) fn is_untouched(&self) -> bool {
        (self.form.as_ref()).is_none_or(|form| form.waiting.is_empty() && form.error.is_none())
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
                DirsAccess::Add(projects, machines) => {
                    Some(AddForm::new(projects, machines, &workspaces, window, cx))
                }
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

    /// What the title bar's ⋯ menu calls them; `None` for a view that lists
    /// none and can't add one, which has nothing to show.
    pub(crate) fn menu_label(&self) -> Option<&'static str> {
        self.shows().then_some(match self.kind {
            Kind::Session => "Extra folders…",
            Kind::Lead => "Projects…",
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

    /// Sends a session's changes to `new` from now on, as once its machine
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
        let workspaces = self.workspaces.read(cx);
        reached.extend((form.waiting.iter()).map(|&ix| workspaces.get(ix).cwd().to_path_buf()));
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

    /// Adds the first project the filter leaves, once something is typed.
    fn add_first_match(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(form) = &self.form else {
            return;
        };
        if form.filter.read(cx).value().trim().is_empty() {
            return;
        }
        let first = form.matches(self.workspaces.read(cx), cx).next();
        if let Some(ix) = first {
            self.change(ix, Change::Add, window, cx);
            self.keep_keyboard(window, cx);
        }
    }

    /// Has the daemon add or remove the folder at `ix` in the workspaces,
    /// unless a change of it is on its way already.
    fn change(
        &mut self,
        ix: usize,
        change: Change,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(form) = &mut self.form else {
            return;
        };
        if form.waiting.contains(&ix) {
            return;
        }
        form.waiting.push(ix);
        form.error = None;
        if change == Change::Add {
            form.filter
                .update(cx, |filter, cx| filter.set_value("", window, cx));
        }
        self.refresh_offer(cx);
        cx.notify();
        let path = self.workspaces.read(cx).get(ix).cwd().to_path_buf();
        let (daemon, session) = (self.target.daemon.clone(), self.target.session.clone());
        cx.spawn(async move |this, cx| {
            let result = match change {
                Change::Add => daemon.add_directory(&session, &path).await,
                Change::Remove => daemon.remove_directory(&session, &path).await,
            };
            let _ = this.update(cx, |this, cx| {
                // The list itself comes with the session's options.
                if let Some(form) = &mut this.form {
                    form.waiting.retain(|&waits| waits != ix);
                    if let Err(error) = result {
                        form.error = Some(error.to_string().into());
                    }
                }
                this.refresh_offer(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Keeps a keyboard that just changed a folder in the popover, as the row
    /// it was on goes, and the filter with the last project: in the filter,
    /// else on Browse….
    fn keep_keyboard(&self, window: &mut Window, cx: &mut App) {
        let Some(form) = (self.form.as_ref()).filter(|_| window.last_input_was_keyboard()) else {
            return;
        };
        let focus = if form.offered.is_empty() {
            form.browse.clone()
        } else {
            form.filter.focus_handle(cx)
        };
        window.focus(&focus, cx);
    }

    /// Opens the folder chooser on the session's machine, to add the folder
    /// chosen, which the list then shows.
    fn browse(&self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(form) = &self.form else {
            return;
        };
        let (projects, machines) = (form.projects.clone(), form.machines.clone());
        let workspaces = self.workspaces.clone();
        let this = cx.weak_entity();
        folder_chooser::open(
            Browse {
                machine: self.machine.clone(),
                start: None,
                title: "Add a folder on",
            },
            &projects,
            &workspaces,
            &machines,
            move |place, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    let ix =
                        (this.workspaces).update(cx, |workspaces, cx| workspaces.index(&place, cx));
                    this.change(ix, Change::Add, window, cx);
                    this.show(cx);
                });
            },
            window,
            cx,
        );
    }

    /// The popover's folders, and below them what adds one.
    fn render_content(
        &self,
        popover: &Entity<PopoverState>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> AnyElement {
        let form = (self.form.as_ref()).filter(|_| self.refused.is_none());
        let add = form.map(|form| {
            self.render_add(form, popover, window, cx)
                .into_any_element()
        });
        let error = (self.form.as_ref()).and_then(|form| form.error.clone());
        let heading = match self.kind {
            Kind::Session => "Extra folders",
            Kind::Lead => "Projects",
        };
        v_flex()
            .w(rems(WIDTH_REMS))
            .max_w_full()
            .min_h_0()
            .text_sm()
            .child(
                v_flex()
                    .min_h_0()
                    .overflow_y_scrollbar()
                    .pt_4()
                    .pb_2()
                    .child(section(heading, cx).pb(space::PART))
                    .child(self.render_listed(window, cx))
                    .children(error.map(|why| {
                        div().px_4().pt(space::PART).child(problem_line(
                            "added-dirs-error",
                            why,
                            cx,
                        ))
                    }))
                    .children(self.refused.clone().map(|why| {
                        div()
                            .id("added-dirs-refused")
                            .test_support()
                            .px_4()
                            .py(space::SIBLING)
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(why)
                    }))
                    .children(add),
            )
            .into_any_element()
    }

    /// The directories listed, and those being added, each with a × where
    /// the session can change them.
    fn render_listed(&self, window: &Window, cx: &Context<'_, Self>) -> impl IntoElement {
        let workspaces = self.workspaces.read(cx);
        let form = self.form.as_ref();
        let waiting = form.map_or(&[][..], |form| &form.waiting);
        let adding = (waiting.iter().copied()).filter(|ix| {
            !self.indices.contains(ix)
                && !self.dirs.iter().any(|dir| dir == workspaces.get(*ix).cwd())
        });
        let listed: Vec<usize> = self.indices.iter().copied().chain(adding).collect();
        let removes = form.is_some() && self.refused.is_none();
        let end = rems(END_REMS);
        let spare = (touch_size(end, window) - end.to_pixels(window.rem_size())) / 2.;
        let rows = listed.iter().enumerate().map(|(n, &ix)| {
            let workspace = workspaces.get(ix);
            let waits = waiting.contains(&ix);
            let said = self.says(ix, &listed, cx);
            let id = format!("added-dir-{n}");
            let remove = (removes || waits).then(|| {
                let label = SharedString::from(format!("Remove {}", said.spoken));
                Button::new(SharedString::from(format!("{id}-remove")))
                    .ghost()
                    .with_size(TOOL)
                    .size(rems(END_REMS))
                    .p_0()
                    .touch_area(window)
                    // What a finger needs more goes into the margin, so the
                    // row stays as tall and the icon keeps its place.
                    .m(-spare)
                    // A child, as Kit's own icons are smaller at this size;
                    // its spinner takes the place.
                    .when(!waits, |button| button.child(row_icon(IconName::Close, cx)))
                    .loading(waits)
                    // Loading alone doesn't mark it unavailable to assistive technology.
                    .disabled(waits)
                    .accessibility_label(label.clone())
                    .tooltip(label)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.change(ix, Change::Remove, window, cx);
                        this.keep_keyboard(window, cx);
                    }))
            });
            row(
                h_flex()
                    .id(SharedString::from(id))
                    // Two folders can share a name.
                    .aria_label(format!("{}, {}", said.name, workspace.path))
                    .test_support(),
                window,
            )
            .child(self.tile(workspace, cx))
            .child(words(said.name, said.parent, cx))
            .children(remove)
        });
        div().id("added-dirs-list").test_support().child(
            v_flex()
                .max_h(rems(ROW_REMS * MAX_ROWS))
                .overflow_y_scrollbar()
                .px(space::SIBLING)
                .when(listed.is_empty(), |list| {
                    list.child(
                        row(h_flex(), window)
                            .text_color(cx.theme().muted_foreground)
                            .child("None"),
                    )
                })
                .children(rows),
        )
    }

    /// Below a hairline: the filter and Browse…, and the projects to add. With
    /// none left to add, Browse… alone.
    fn render_add(
        &self,
        form: &AddForm,
        popover: &Entity<PopoverState>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> impl IntoElement {
        let popover = popover.clone();
        let browse = Button::new("added-dirs-browse")
            .track_focus(&form.browse)
            .outline()
            .with_size(FIELD)
            .touch_row(window)
            .flex_shrink_0()
            .icon(IconName::FolderOpen)
            .label("Browse…")
            .on_click(cx.listener(move |this, _, window, cx| {
                popover.update(cx, |popover, cx| popover.dismiss(window, cx));
                this.browse(window, cx);
            }));
        let muted = cx.theme().muted_foreground;
        let part = v_flex().child(Separator::horizontal().mt(space::GROUP).mb_4());
        if form.offered.is_empty() {
            return part
                .child(section("Add a folder", cx).pb(space::SIBLING))
                .child(h_flex().px_4().pb(space::SIBLING).child(browse));
        }
        let matches: Vec<usize> = form.matches(self.workspaces.read(cx), cx).collect();
        let none = matches.is_empty();
        let rows: Vec<AnyElement> = (matches.into_iter().enumerate())
            .map(|(n, ix)| {
                self.render_project(n, ix, form, window, cx)
                    .into_any_element()
            })
            .collect();
        part.child(section("Add a project", cx).pb(space::SIBLING))
            .child(
                h_flex()
                    .px_4()
                    .pb(space::SIBLING)
                    .gap(space::SIBLING)
                    .child(
                        div()
                            .id("added-dirs-filter")
                            .test_support()
                            .flex_1()
                            .min_w_0()
                            .child(
                                Input::new(&form.filter)
                                    .with_size(FIELD)
                                    .touch_row(window)
                                    .prefix(row_icon(IconName::Search, cx))
                                    .cleanable(true),
                            ),
                    )
                    .child(browse),
            )
            .child(
                div().id("add-projects-list").test_support().child(
                    v_flex()
                        .max_h(rems(ROW_REMS * MAX_ROWS))
                        .overflow_y_scrollbar()
                        .px(space::SIBLING)
                        .when(none, |list| {
                            list.child(
                                row(h_flex(), window)
                                    .text_color(muted)
                                    .child("No matching projects"),
                            )
                        })
                        .children(rows),
                ),
            )
    }

    /// Row `n` of the projects offered, the one at `ix` in the workspaces: a
    /// click, or Enter once Tab is at it, adds it.
    fn render_project(
        &self,
        n: usize,
        ix: usize,
        form: &AddForm,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> impl IntoElement {
        let id = SharedString::from(format!("add-project-{n}"));
        let focus =
            (window.use_keyed_state((ElementId::from(id.clone()), "focus"), cx, |_, cx| {
                cx.focus_handle().tab_stop(true)
            }))
            .read(cx)
            .clone();
        let workspace = self.workspaces.read(cx).get(ix);
        let said = self.says(ix, &form.offered, cx);
        row(ListItem::new(id), window)
            .text_sm()
            .accessibility_label(format!("Add {}", said.spoken))
            .rounded(cx.theme().radius)
            .track_focus(&focus)
            .when(focus.is_focused(window), |row| {
                row.bg(cx.theme().list_active)
            })
            // As Kit's Button does: a click leaves the keyboard where it was.
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .on_click(cx.listener(move |this, _, window, cx| {
                this.change(ix, Change::Add, window, cx);
                this.keep_keyboard(window, cx);
            }))
            .child(
                h_flex()
                    .gap(space::SIBLING)
                    .child(self.tile(workspace, cx))
                    .child(words(said.name, said.parent, cx))
                    // As wide as the × above, so the two line up.
                    .child(
                        h_flex()
                            .size(rems(END_REMS))
                            .flex_shrink_0()
                            .justify_center()
                            .child(row_icon(IconName::Plus, cx)),
                    ),
            )
    }

    /// What the row of the folder at `ix` says: its name, and the folder it is
    /// in unless it is a project whose name no other of `rows` has.
    fn says(&self, ix: usize, rows: &[usize], cx: &App) -> Said {
        let workspaces = self.workspaces.read(cx);
        let called = |ix| -> (SharedString, bool) {
            let workspace: &Workspace = workspaces.get(ix);
            if self.is_project(workspace, cx) {
                (workspace.name.clone(), true)
            } else {
                (folder_name(workspace.cwd()).into(), false)
            }
        };
        let (name, project) = called(ix);
        let shared = (rows.iter()).any(|&other| other != ix && called(other).0 == name);
        let parent = (workspaces.path_style(&self.machine))
            .parent(workspaces.get(ix).cwd())
            .filter(|_| shared || !project)
            .map(|parent| {
                let home = workspaces.home(&self.machine);
                SharedString::from(tilde(&parent, home.as_deref()))
            });
        let spoken = match &parent {
            Some(parent) if shared => format!("{name}, {parent}").into(),
            _ => name.clone(),
        };
        Said {
            name,
            parent,
            spoken,
        }
    }

    fn is_project(&self, workspace: &Workspace, cx: &App) -> bool {
        (self.form.as_ref()).is_some_and(|form| form.is_project(workspace, cx))
    }

    /// A project's badge, or a folder's icon in the same room.
    fn tile(&self, workspace: &Workspace, cx: &App) -> AnyElement {
        let side = rems(TILE_REMS);
        if self.is_project(workspace, cx) {
            return Badge::new(workspace.mark(), side).into_any_element();
        }
        h_flex()
            .size(side)
            .flex_shrink_0()
            .justify_center()
            .child(row_icon(IconName::Folder, cx))
            .into_any_element()
    }
}

/// What a folder's row says.
struct Said {
    name: SharedString,
    /// The folder it is in, where the row shows it.
    parent: Option<SharedString>,
    /// What its button calls it: with the folder it is in, where another row
    /// has its name.
    spoken: SharedString,
}

/// What a click asks the daemon to do with a folder.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Change {
    Add,
    Remove,
}

/// A small heading over a part of the popover.
fn section(heading: &'static str, cx: &App) -> Div {
    div()
        .px_4()
        .text_xs()
        .line_height(rems(1.))
        .font_semibold()
        .text_color(cx.theme().muted_foreground)
        .child(heading)
}

/// A row's frame: its button's own frame pads its right edge.
fn row<E: Styled>(row: E, window: &Window) -> E {
    row.min_h(touch_size(rems(ROW_REMS), window))
        .gap(space::SIBLING)
        .pl(space::SIBLING)
        .pr(space::PART)
        .py(space::PART)
}

/// A row's icon: 16 px, muted.
fn row_icon(icon: IconName, cx: &App) -> Icon {
    Icon::new(icon)
        .size_4()
        .text_color(cx.theme().muted_foreground)
}

/// A folder's name, whole, and after it the folder it is in, muted, which
/// gives way.
fn words(name: SharedString, parent: Option<SharedString>, cx: &App) -> impl IntoElement {
    h_flex()
        .flex_1()
        .min_w_0()
        .gap(space::SIBLING)
        .child(div().min_w_0().child(name))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .children(parent),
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

impl Render for AddedDirs {
    fn render(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        if !self.shows() {
            return div().into_any_element();
        }
        let this = cx.entity().downgrade();
        // Where the keyboard is as it opens: the filter, while it shows.
        let focus = (self.form.as_ref())
            .filter(|form| self.refused.is_none() && !form.offered.is_empty())
            .map(|form| form.filter.focus_handle(cx));
        let asked = std::mem::take(&mut self.show_asked);
        menus::fit_popover(Popover::new("added-dirs"), window)
            .anchor(Anchor::TopRight)
            .when(asked, |popover| popover.open(true))
            .when_some(focus, |popover, focus| popover.track_focus(&focus))
            // The ⋯ button's bottom right corner, where the title bar places
            // this view: its menu opens the list.
            .trigger(HangPoint)
            .p_0()
            .content(move |_, window, cx| {
                let popover = cx.entity();
                (this.update(cx, |this, cx| this.render_content(&popover, window, cx)))
                    .unwrap_or_else(|_| div().into_any_element())
            })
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
