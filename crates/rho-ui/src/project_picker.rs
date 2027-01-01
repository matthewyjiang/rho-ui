//! The project a new session starts in, chosen in the project window that
//! New session opens over the draft ([`crate::draft::DraftView`]): a
//! searchable list of the user's [`Projects`] on every machine, the draft's
//! own first, then the rest most recently used first, and under them No
//! project, in sight however long the list (see [`session`]). A project is
//! one repository, whichever machines hold a checkout of it and whatever
//! branch each is on, so it lists once.
//! A project on another machine offers to clone. Moving a draft to a
//! machine without a checkout clones the project there before it sends.
//! A link or a path in search offers to add that project, with the link
//! filled in or the folder chooser opened there. Remove takes a project off
//! the list. Under the composer, a git project offers a new worktree for
//! the session instead of its checkout; see [`Checkout`]. The choice holds
//! for new sessions after it, across runs too ([`LastCheckout`]).
//!
//! No project starts the session in a scratch folder of its own instead
//! (see [`crate::no_project`]), for work that belongs to no repository. It
//! is the draft's default only while the user has no project at all.
//!
//! A project's age and the check read [`Workspaces`]: the saved sessions
//! date each folder, and its repository says which project it is in, so a
//! session in a worktree counts for its project.
//!
//! A lead's draft's picker ([`ProjectPicker::for_lead`]) uses the same
//! window, where every row checks: any number of projects for the lead to
//! work in, on the machine the lead will run on (see [`lead`]), which the
//! page's machine control chooses. It has no No project, as a lead always
//! works in its own folder, and no checkout choice. Switching machines
//! moves each pick to its project's checkout on the new one; a pick it
//! lacks stays checked in amber, which the lead doesn't get, with its
//! project's clone offered.

mod add;
pub(crate) use add::AddProject;
mod lead;
mod session;

use std::{collections::HashSet, path::PathBuf, time::Duration};

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    label::Label,
    list::{ListDelegate, ListEvent, ListItem, ListState},
    menu::{PopupMenu, PopupMenuItem},
    spinner::Spinner,
    tooltip::Tooltip,
    v_flex, ActiveTheme as _, Disableable as _, Icon, IconName, IndexPath, Sizable as _, Size,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    accesskit::Toggled, div, px, rems, AnyElement, App, AppContext as _, BorrowAppContext as _,
    Context, Div, Entity, EventEmitter, FocusHandle, Focusable as _, Global,
    InteractiveElement as _, IntoElement, MouseButton, ParentElement as _, Pixels, Render,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Task, WeakEntity,
    Window,
};

use rho_ui_core::{Checkout, Kind};

use crate::{
    badge::Badge,
    cloning::Source,
    folders::Typed,
    held_menu::{HeldMenu, HeldMenuExt as _},
    machine_icon::MachineIcon,
    machines::{self, KnownDaemons, MachineId, Machines, Place, Presence},
    projects::Projects,
    repo,
    session_list::contains_ignore_case,
    store::{Key, StateDb},
    time,
    workspaces::{Workspace, Workspaces},
};

use crate::design::{space, TOOL};
use lead::{Landing, LeadPicks};

gpui_kit::actions!(
    project_picker,
    [
        /// Check or uncheck the selected project in the project window.
        CheckProject
    ]
);

/// The project window's key context.
const CONTEXT: &str = "ProjectWindow";

/// Binds Space in the project window to [`CheckProject`]. Call it after
/// `gpui_kit::init`.
pub(crate) fn init(cx: &mut App) {
    cx.bind_keys([gpui_kit::KeyBinding::new(
        "space",
        CheckProject,
        Some(CONTEXT),
    )]);
}

/// The search field's height: Kit's medium input is `h_8`, 2 rem, over
/// [`SEARCH_BORDER`].
const SEARCH_REMS: f32 = 2.;
/// The border under the search field.
#[expect(clippy::disallowed_methods, reason = "a border is a pixel")]
const SEARCH_BORDER: Pixels = px(1.);
/// A [`project_row`]'s height: measured at 51.5 px with a 16 px rem
/// (3.219 rem) and 64.5 px with a 20 px rem (3.225 rem), in the default
/// font and Noto Sans. Both lists of the added directories' popover draw
/// them.
pub(crate) const ROW_REMS: f32 = 3.22;
/// How long Kit's search field keeps its spinner after a search ends: its
/// 100 ms against flicker (gpui-component 1.1.0 `list.rs`, `search`), and
/// three 60 Hz frames more, as that timer starts a moment after this one.
const SPINNER_LINGER: Duration = Duration::from_millis(150);
/// How faint a row is that can't be picked as it is: a project on a
/// machine rho-ui can't reach, or elsewhere with no origin to clone.
const UNAVAILABLE_OPACITY: f32 = 0.6;

/// Where a draft's session starts, as its picker checks it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Pick {
    /// In this directory: a project's folder, or one in it.
    Folder(Place),
    /// In no project: in a scratch folder of its own on this machine.
    NoProject(MachineId),
}

impl Pick {
    pub(crate) fn machine(&self) -> &MachineId {
        match self {
            Pick::Folder(place) => &place.machine,
            Pick::NoProject(machine) => machine,
        }
    }

    pub(crate) fn folder(&self) -> Option<&Place> {
        match self {
            Pick::Folder(place) => Some(place),
            Pick::NoProject(_) => None,
        }
    }

    /// The directory a draft here works in: the folder, or in no project
    /// none yet, as its session's folder is made when it opens.
    pub(crate) fn cwd(&self) -> Place {
        match self {
            Pick::Folder(place) => place.clone(),
            Pick::NoProject(machine) => Place::new(machine.clone(), PathBuf::new()),
        }
    }
}

/// Where a session's draft starts, and the other projects its session
/// reaches, by index into the workspaces: checkouts on the same machine,
/// none in no project.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Start {
    pub(crate) pick: Pick,
    pub(crate) added: Vec<usize>,
}

impl Start {
    /// Starting at `pick`, reaching nothing else.
    pub(crate) fn alone(pick: Pick) -> Self {
        Self {
            pick,
            added: Vec::new(),
        }
    }
}

/// What the picker picks.
enum Mode {
    /// Where a session's draft starts.
    Start(Start),
    /// The projects a lead's draft picks for its lead.
    Lead(LeadPicks),
}

/// What the picker tells its draft.
pub(crate) enum PickerEvent {
    /// The user chose where the new session starts.
    Picked(Start),
    /// The user chose the machine a lead's draft's lead runs on.
    Machine(MachineId),
    /// The user left the search with Escape: back to the composer.
    Dismissed,
    Cloned(Start, gpui_kit::EntityId),
    CloneStopped,
}

/// The checkout the user last chose in any draft, remembered across runs
/// under [`Key::Checkout`]. A global, as each draft has its own picker and
/// a new one starts with the last choice.
#[derive(Debug)]
pub(crate) struct LastCheckout {
    checkout: Checkout,
    db: StateDb,
}

impl Global for LastCheckout {}

impl LastCheckout {
    /// Loads the saved choice: Local unless New worktree was chosen.
    pub(crate) fn load(db: &StateDb) -> Self {
        let checkout = match db.get(Key::Checkout).as_deref() {
            Some("new-worktree") => Checkout::NewWorktree,
            _ => Checkout::Local,
        };
        Self {
            checkout,
            db: db.clone(),
        }
    }

    fn get(cx: &App) -> Checkout {
        cx.try_global::<Self>()
            .map_or(Checkout::Local, |this| this.checkout)
    }

    /// Chooses `checkout`, and saves it.
    fn set(checkout: Checkout, cx: &mut App) {
        cx.update_global(|this: &mut Self, _| {
            this.checkout = checkout;
            let value = match checkout {
                Checkout::Local => "local",
                Checkout::NewWorktree => "new-worktree",
            };
            this.db.set(Key::Checkout, value);
        });
    }
}

/// The project list, for one draft.
pub(crate) struct ProjectPicker {
    list: Entity<ListState<ProjectList>>,
    projects: Entity<Projects>,
    dialog: Option<gpui_kit::component::dialog::DialogId>,
    /// The project window's own, which has the keyboard when no field does.
    window_focus: FocusHandle,
    /// How many times a session's draft has moved, by any way: a clone or
    /// folder that lands after it moved again only joins the list.
    moves: u64,
    _subscriptions: [Subscription; 5],
}

impl EventEmitter<PickerEvent> for ProjectPicker {}

impl ProjectPicker {
    /// A session's draft's picker over `projects` on `machines`, with
    /// `current` checked.
    pub(crate) fn new(
        workspaces: &Entity<Workspaces>,
        projects: &Entity<Projects>,
        machines: &Entity<Machines>,
        current: Pick,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        let mode = Mode::Start(Start::alone(current));
        Self::with_mode(workspaces, projects, machines, mode, window, cx)
    }

    /// A lead's draft's picker over `projects`, for a lead on `machine`,
    /// with none picked.
    pub(crate) fn for_lead(
        workspaces: &Entity<Workspaces>,
        projects: &Entity<Projects>,
        machines: &Entity<Machines>,
        machine: MachineId,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        let mode = Mode::Lead(LeadPicks::new(machine));
        Self::with_mode(workspaces, projects, machines, mode, window, cx)
    }

    fn with_mode(
        workspaces: &Entity<Workspaces>,
        projects: &Entity<Projects>,
        machines: &Entity<Machines>,
        mode: Mode,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        let delegate = ProjectList::new(
            cx.weak_entity(),
            workspaces.clone(),
            projects.clone(),
            machines.clone(),
            mode,
            cx,
        );
        let list = cx.new(|cx| ListState::new(delegate, window, cx).searchable(true));
        let search = list.read(cx).focus_handle(cx);
        let subscriptions = [
            cx.subscribe_in(
                &list,
                window,
                |this, list, event: &ListEvent, window, cx| match event {
                    ListEvent::Confirm(ix) => this.pick(*ix, window, cx),
                    ListEvent::Cancel => {
                        list.update(cx, |list, cx| list.set_selected_index(None, window, cx));
                        // Kit closes the project window on the same Escape.
                        this.dismissed(cx);
                        cx.emit(PickerEvent::Dismissed);
                    }
                    ListEvent::Select(_) => {}
                },
            ),
            // New sessions date the projects; a fresh read can rename one.
            cx.observe_in(workspaces, window, |this, _, window, cx| {
                this.relist(window, cx, |list, cx| list.refilter(cx));
            }),
            // Another draft, or this one, added or removed a project.
            cx.observe_in(projects, window, |this, _, window, cx| {
                this.relist(window, cx, |list, cx| list.sync(cx));
            }),
            // A machine came, went or was renamed.
            cx.observe_in(machines, window, |this, _, window, cx| {
                this.relist(window, cx, |list, cx| list.refilter(cx));
            }),
            // The keyboard's row shows only while the keyboard is here, so
            // it never looks like a second choice next to the check: Escape
            // and a search without the keyboard clear it too, and so does a
            // click elsewhere.
            cx.on_blur(&search, window, |this, window, cx| {
                this.list.update(cx, |list, cx| {
                    list.set_selected_index(None, window, cx);
                });
                // GPUI tells of focus as it draws the window, when a notify
                // schedules no frame.
                let list = this.list.entity_id();
                cx.defer(move |cx| cx.notify(list));
            }),
        ];
        Self {
            list,
            projects: projects.clone(),
            dialog: None,
            window_focus: cx.focus_handle(),
            moves: 0,
            _subscriptions: subscriptions,
        }
    }

    /// Where the session works: the project's checkout, or a new worktree
    /// of it, which the daemon adds only as the session starts. The user's
    /// last choice ([`LastCheckout`]), but the checkout outside git and in
    /// no project, which leaves the choice for the next git project.
    pub(crate) fn checkout(&self, cx: &App) -> Checkout {
        if self.in_repository(cx) {
            LastCheckout::get(cx)
        } else {
            Checkout::Local
        }
    }

    fn set_checkout(checkout: Checkout, cx: &mut Context<'_, Self>) {
        LastCheckout::set(checkout, cx);
        cx.notify();
    }

    /// Whether the draft's directory is in a git repository, as far as its
    /// repository has been read: only one has worktrees to add.
    fn in_repository(&self, cx: &App) -> bool {
        let list = self.list.read(cx).delegate();
        let workspaces = list.workspaces.read(cx);
        list.start()
            .and_then(Pick::folder)
            .and_then(|folder| workspaces.find(&[folder]))
            .is_some_and(|ix| workspaces.get(ix).is_repository())
    }

    /// Where a session's draft's session starts, as checked; `None` in a
    /// lead's draft.
    pub(crate) fn current<'a>(&self, cx: &'a App) -> Option<&'a Pick> {
        self.current_start(cx).map(|start| &start.pick)
    }

    /// Where a session's draft's session starts, with what else it
    /// reaches; `None` in a lead's draft.
    pub(crate) fn current_start<'a>(&self, cx: &'a App) -> Option<&'a Start> {
        match &self.list.read(cx).delegate().mode {
            Mode::Start(start) => Some(start),
            Mode::Lead(_) => None,
        }
    }

    /// The projects the draft's session reaches besides its own, by index
    /// into the workspaces: a session's added ones, or a lead's picks where
    /// they land on its machine, in the order picked.
    pub(crate) fn added_projects(&self, cx: &App) -> Vec<usize> {
        let list = self.list.read(cx).delegate();
        match &list.mode {
            Mode::Start(start) => start.added.clone(),
            Mode::Lead(_) => list.landing(cx).map_or_default(|landing| landing.here()),
        }
    }

    /// The projects the user checked besides a session's own, by index into
    /// the workspaces: a session's added ones, or a lead's picks as they
    /// were picked, wherever they land.
    pub(crate) fn checked_projects(&self, cx: &App) -> Vec<usize> {
        match &self.list.read(cx).delegate().mode {
            Mode::Start(start) => start.added.clone(),
            Mode::Lead(picks) => picks.picked().to_vec(),
        }
    }

    fn machine_choices(&self, cx: &App) -> Vec<MachineChoice> {
        let list = self.list.read(cx).delegate();
        let mut choices = MachineChoice::all(list.machines.read(cx), cx);
        for choice in &mut choices {
            if choice.unavailable {
                continue;
            }
            if let Some(picks) = list.lead() {
                let there = picks.land_on(&choice.id, list.workspaces.read(cx), &list.known);
                choice.note = lead::picks_note(there.here().len(), there.total());
            } else if choice.id != *list.machine()
                && self.in_project(cx)
                && list.checkout_on(&choice.id, cx).is_none()
            {
                choice.unavailable = list.current_source(cx).is_none();
                choice.note = Some(
                    if choice.unavailable {
                        "No Git remote to clone from"
                    } else {
                        "Clones it first"
                    }
                    .into(),
                );
            }
        }
        choices
    }

    /// Runs the session on `machine`: moves the draft to its project's
    /// checkout there, or with none, to the machine's home folder; in no
    /// project, it stays in none.
    /// In a lead's draft, moves the lead to `machine`.
    fn choose_machine(
        &mut self,
        machine: MachineId,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let list = self.list.read(cx).delegate();
        // Already there, maybe in a worktree or subfolder: stay.
        if machine == *list.machine() {
            return;
        }
        match list.start() {
            None => {
                cx.emit(PickerEvent::Machine(machine));
                return;
            }
            Some(Pick::NoProject(_)) => {
                cx.emit(PickerEvent::Picked(Start::alone(Pick::NoProject(machine))));
                return;
            }
            Some(Pick::Folder(_)) => {}
        }
        if self.in_project(cx) && list.checkout_on(&machine, cx).is_none() {
            if let Some(source) = list.current_source(cx) {
                self.clone_to(source, machine, window, cx);
            }
            return;
        }
        let Some(target) = list.checkout_on(&machine, cx).or_else(|| {
            let home = list.workspaces.read(cx).home(&machine)?;
            Some(Place::new(machine.clone(), home))
        }) else {
            cx.emit(PickerEvent::Picked(Start::alone(Pick::NoProject(machine))));
            return;
        };
        // The added projects go along to their checkouts there, if it has
        // them.
        let added = list.added_on(&machine, &target, cx);
        cx.emit(PickerEvent::Picked(Start {
            pick: Pick::Folder(target),
            added,
        }));
    }

    /// Puts `query` in the search, with the keyboard there, as browsing
    /// folders does.
    fn search(&mut self, query: &str, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.list.update(cx, |list, cx| {
            list.set_query(query, window, cx);
            list.focus(window, cx);
        });
    }

    /// Lists the projects again with `change`, keeping the keyboard on the
    /// project it was on: `ListState` keeps the selection as a row number,
    /// which a new order would hand to another project.
    fn relist(
        &mut self,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
        change: impl FnOnce(&mut ProjectList, &mut Context<'_, ListState<ProjectList>>),
    ) {
        self.list.update(cx, |list, cx| {
            let before = list
                .selected_index()
                .and_then(|ix| list.delegate().rows.get(ix.row).cloned());
            change(list.delegate_mut(), cx);
            if let Some(before) = before {
                let rows = &list.delegate().rows;
                // A clone that landed is a project now, still the first row.
                let landed = matches!(before, Row::Clone(_)) && !rows.is_empty();
                let row =
                    (rows.iter().position(|row| *row == before)).or_else(|| landed.then_some(0));
                list.set_selected_index(row.map(|row| IndexPath::default().row(row)), window, cx);
            }
            cx.notify();
        });
        // A lead's draft names where its picks land, which this can change.
        cx.notify();
    }

    /// Checks `start`, as the draft moved there, and clears the search.
    /// The list now shows its machine's checkouts.
    pub(crate) fn set_current(
        &mut self,
        start: Start,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.moves += 1;
        self.list.update(cx, |list, cx| {
            if let Mode::Start(current) = &mut list.delegate_mut().mode {
                *current = start;
            }
            list.set_query("", window, cx);
            cx.notify();
        });
    }

    /// Moves a lead's draft's picks to `machine`, as the draft moved
    /// there, and clears the search: each lands on its project's checkout
    /// there, if the machine has one.
    pub(crate) fn set_machine(
        &mut self,
        machine: MachineId,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.change_picks(window, cx, |picks, _, _| picks.set_machine(machine));
        self.list
            .update(cx, |list, cx| list.set_query("", window, cx));
    }

    /// Changes a lead's draft's picks with `change`, given where they land
    /// now, and lists them again.
    fn change_picks(
        &mut self,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
        change: impl FnOnce(&mut LeadPicks, &Landing, &Workspaces),
    ) {
        self.moves += 1;
        self.relist(window, cx, |list, cx| {
            let Some(landing) = list.landing(cx) else {
                return;
            };
            let workspaces = list.workspaces.clone();
            if let Mode::Lead(picks) = &mut list.mode {
                change(picks, &landing, workspaces.read(cx));
            }
            list.refilter(cx);
        });
    }

    /// Whether this is a session's draft's picker or a lead's.
    pub(crate) fn kind(&self, cx: &App) -> Kind {
        match self.list.read(cx).delegate().mode {
            Mode::Start(_) => Kind::Session,
            Mode::Lead(_) => Kind::Lead,
        }
    }

    /// Puts the keyboard in the search field, the draft's project
    /// selected, else the first project: Enter takes a project, and No
    /// project is a click under the list. A lead's draft selects its first
    /// project.
    pub(crate) fn focus(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.list.update(cx, |list, cx| {
            let delegate = list.delegate();
            let first = delegate
                .rows
                .iter()
                .position(|row| *row != Row::NoneHere)
                .map(|row| IndexPath::default().row(row));
            let row = delegate
                .current_row()
                .or(first)
                .or_else(|| (!delegate.rows.is_empty()).then(IndexPath::default));
            list.set_selected_index(row, window, cx);
            list.focus(window, cx);
        });
    }

    /// A project row picks or checks it. A typed path or repository opens
    /// a chooser; neither starts work just from a search.
    fn pick(&mut self, ix: IndexPath, window: &mut Window, cx: &mut Context<'_, Self>) {
        let list = self.list.read(cx).delegate();
        let root = match list.rows.get(ix.row).cloned() {
            Some(Row::Project(ix)) if list.lead().is_some() => {
                self.toggle_check(ix, window, cx);
                return;
            }
            Some(Row::Missing(pick)) => {
                self.change_picks(window, cx, |picks, _, _| picks.unpick(pick));
                return;
            }
            // With projects checked, it starts in them, this one too, unless
            // it can't join them.
            Some(Row::Project(ix)) if !list.checks.is_empty() => {
                if list.joins(ix, cx) {
                    self.start_checked(Some(ix), window, cx);
                }
                return;
            }
            // A session's draft moves there, whichever machine holds it.
            Some(Row::Project(ix)) => {
                let workspace = list.workspaces.read(cx).get(ix);
                if !list.takes_drafts(workspace.machine(), cx) {
                    return;
                }
                workspace.place().clone()
            }
            Some(Row::Add(folder)) => {
                self.close_window(window, cx);
                let view =
                    AddProject::for_draft(self, folder.root.machine, String::new(), window, cx);
                view.update(cx, |view, cx| {
                    view.choose_folder(Some(folder.root.path), window, cx);
                });
                return;
            }
            Some(Row::Elsewhere(ix)) => {
                let workspace = list.workspaces.read(cx).get(ix);
                if let Some(source) = workspace.origin().and_then(Source::new) {
                    self.clone_repo(source, window, cx);
                } else {
                    let path = workspace.path.clone();
                    self.search(&path, window, cx);
                }
                return;
            }
            Some(Row::Clone(_)) => {
                self.offer(list.query.clone(), window, cx);
                return;
            }
            Some(Row::NoneHere) | None => return,
        };
        self.chose(root, window, cx);
    }

    /// Takes `root`, a project the user just chose, added or cloned: the
    /// session starts there, or a lead's draft picks it.
    fn chose(&mut self, root: Place, window: &mut Window, cx: &mut Context<'_, Self>) {
        let list = self.list.read(cx).delegate();
        let workspaces = list.workspaces.clone();
        let ix = workspaces.update(cx, |workspaces, cx| workspaces.index(&root, cx));
        let list = self.list.read(cx).delegate();
        if list.lead().is_none() {
            // With projects checked, it joins them if it can.
            if !list.checks.is_empty() && list.checkable(ix, cx) {
                self.start_checked(Some(ix), window, cx);
            } else {
                self.picked(Start::alone(Pick::Folder(root)), window, cx);
            }
            return;
        }
        self.change_picks(window, cx, |picks, _, workspaces| {
            picks.pick(ix, workspaces);
        });
        self.list
            .update(cx, |list, cx| list.set_query("", window, cx));
    }

    /// Starts the session at `start`, closing the project window.
    fn picked(&mut self, start: Start, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.close_window(window, cx);
        cx.emit(PickerEvent::Picked(start));
    }

    /// Takes `root`, a project that landed after a clone or a lookup that
    /// started after `moves` moves: the session starts there, unless the
    /// draft moved since.
    fn landed(
        &mut self,
        root: Place,
        moves: u64,
        operation: gpui_kit::EntityId,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if self.moves != moves {
            return;
        }
        if self.kind(cx) == Kind::Session {
            self.close_window(window, cx);
            let list = self.list.read(cx).delegate();
            let added = if list.machine() == &root.machine {
                Vec::new()
            } else {
                list.added_on(&root.machine, &root, cx)
            };
            cx.emit(PickerEvent::Cloned(
                Start {
                    pick: Pick::Folder(root),
                    added,
                },
                operation,
            ));
        } else {
            self.chose(root, window, cx);
        }
    }

    fn clone_repo(&mut self, source: Source, window: &mut Window, cx: &mut Context<'_, Self>) {
        let machine = self.list.read(cx).delegate().machine().clone();
        self.clone_to(source, machine, window, cx);
    }

    fn clone_to(
        &mut self,
        source: Source,
        machine: MachineId,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.close_window(window, cx);
        if let Some(active) = self.projects.read(cx).running(&machine, &source, cx) {
            self.follow_clone(&active, cx);
            AddProject::show(&active, window, cx);
            return;
        }
        self.start_clone(cx);
        let view = AddProject::for_draft(self, machine, source.url.clone(), window, cx);
        view.update(cx, |view, cx| view.clone_repo(source, window, cx));
    }

    fn follow_clone(&mut self, active: &Entity<AddProject>, cx: &mut Context<'_, Self>) {
        let picker = cx.weak_entity();
        if !active.read(cx).for_picker(&picker, self.moves) {
            self.start_clone(cx);
            active.update(cx, |operation, _| operation.follow(picker, self.moves));
        }
    }

    fn start_clone(&mut self, cx: &mut Context<'_, Self>) {
        if self.pending_clone(cx).is_some() {
            cx.emit(PickerEvent::CloneStopped);
        }
        self.moves += 1;
    }

    pub(crate) fn pending_clone(&self, cx: &App) -> Option<gpui_kit::EntityId> {
        let picker = &self.list.read(cx).delegate().picker;
        self.projects
            .read(cx)
            .clones()
            .iter()
            .find(|view| view.read(cx).for_picker(picker, self.moves))
            .map(Entity::entity_id)
    }

    fn render_add(cx: &mut Context<'_, Self>) -> Button {
        Button::new("project-add")
            .ghost()
            .with_size(TOOL)
            .px_3()
            .accessibility_label("Add a project…")
            .child(
                h_flex()
                    .gap(space::SIBLING)
                    .child(folder_tile(Icon::new(IconName::Plus), LINE_TILE_REMS, cx))
                    .child(Label::new("Add a project…").text_sm()),
            )
            .on_click(cx.listener(|this, _, window, cx| this.add_project(window, cx)))
    }

    pub(crate) fn in_project(&self, cx: &App) -> bool {
        self.list.read(cx).delegate().checked.is_some()
    }

    /// The user's projects.
    pub(crate) fn projects(&self) -> &Entity<Projects> {
        &self.projects
    }

    /// Whether the window has any project to list, on any machine.
    pub(crate) fn has_projects(&self, cx: &App) -> bool {
        !self.list.read(cx).delegate().listed(cx).is_empty()
    }

    pub(crate) fn add_project(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.offer(String::new(), window, cx);
    }

    fn offer(&mut self, query: String, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.close_window(window, cx);
        let machine = self.list.read(cx).delegate().machine().clone();
        let view = AddProject::for_draft(self, machine, query, window, cx);
        AddProject::show(&view, window, cx);
    }
}

/// The machine menu: `choices`, `current` checked, each choosing its
/// machine for `view`'s draft.
fn machine_menu(
    menu: PopupMenu,
    choices: &[MachineChoice],
    current: &MachineId,
    view: &WeakEntity<ProjectPicker>,
) -> PopupMenu {
    choices.iter().fold(menu, |menu, choice| {
        let (view, machine) = (view.clone(), choice.id.clone());
        let item = machine_item(choice);
        menu.item(
            item.checked(choice.id == *current)
                .disabled(
                    choice.unavailable || !choice.presence.takes_drafts() && choice.id != *current,
                )
                .on_click(move |_, window, cx| {
                    let _ = view.update(cx, |picker, cx| {
                        picker.choose_machine(machine.clone(), window, cx);
                    });
                }),
        )
    })
}

/// A machine in the machine menu: its label, whether it is connected,
/// and how its item draws.
struct MachineChoice {
    unavailable: bool,
    id: MachineId,
    label: SharedString,
    icon: MachineIcon,
    note: Option<SharedString>,
    presence: Presence,
}

impl MachineChoice {
    fn all(machines: &Machines, cx: &App) -> Vec<Self> {
        machines
            .iter()
            .map(|m| m.id.clone())
            .chain(machines.indirect(cx))
            .map(|id| {
                let daemon = KnownDaemons::of(&id, cx);
                let indirect = id.linked_daemon().is_some();
                Self {
                    label: machines.label(&id),
                    icon: machines.icon(&id),
                    presence: machines.presence(&id, daemon.as_ref()),
                    id,
                    unavailable: indirect,
                    note: indirect.then(|| "Connect directly to clone projects".into()),
                }
            })
            .collect()
    }
}

/// A machine's menu item: its icon, with the dot that says whether it is
/// there as the Machines page's does, and its label, then at the right, in
/// a lead's draft, what it says of the picks it holds, then "This machine"
/// for this one, or asleep, after a moon, or unreachable since when. It is
/// named by its label, and UI tests
/// find it by its element ID, `machine-<id>`, too, and what it says of
/// being there by `machine-<id>-presence`.
fn machine_item(choice: &MachineChoice) -> PopupMenuItem {
    let id = SharedString::from(format!("machine-{}", choice.id));
    let presence_id = SharedString::from(format!("machine-{}-presence", choice.id));
    let label = choice.label.clone();
    let name = label.clone();
    let note = choice.note.clone();
    let (icon, presence) = (choice.icon, choice.presence);
    let says: Option<SharedString> = match presence {
        Presence::Online if choice.id.is_local() => {
            crate::machines::THIS_MACHINE_TAG.map(Into::into)
        }
        _ => presence.words().map(Into::into),
    };
    PopupMenuItem::element(move |_, cx| {
        let color = presence.color(cx);
        let theme = cx.theme();
        let asleep = presence.is_asleep();
        h_flex()
            .id(id.clone())
            .test_support()
            .aria_label(label.clone())
            .w_full()
            .gap_2()
            .child(icon.with_status(Size::Small, color))
            .child(label.clone())
            .child(div().flex_1().min_w_4())
            .child(
                h_flex()
                    .gap_2()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .children(note.clone())
                    .children(says.clone().map(|text| {
                        h_flex()
                            .id(presence_id.clone())
                            .test_support()
                            .aria_label(text.clone())
                            .gap_1()
                            .when(asleep, |this| this.child(machines::moon(theme)))
                            .child(text)
                    })),
            )
    })
    .accessibility_label(name)
}

#[cfg(test)]
impl ProjectPicker {
    /// The row the keyboard is on, as its row's element ID, for UI tests.
    pub(crate) fn selected_row(&self, cx: &App) -> Option<String> {
        let list = self.list.read(cx);
        let delegate = list.delegate();
        Some(match delegate.rows.get(list.selected_index()?.row)? {
            Row::Project(ix) => {
                element_id(delegate.workspaces.read(cx).get(*ix).place()).to_string()
            }
            Row::Elsewhere(ix) => {
                elsewhere_id(delegate.workspaces.read(cx).get(*ix).place()).to_string()
            }
            Row::Add(_) => "project-typed".to_owned(),
            Row::Missing(pick) => {
                lead::missing_id(delegate.workspaces.read(cx).get(*pick).place()).to_string()
            }
            Row::NoneHere => lead::NONE_HERE_ID.to_owned(),
            Row::Clone(_) => "project-clone-url".to_owned(),
        })
    }
}

/// A project row's element ID: `project-<machine>:<path>`.
fn element_id(place: &Place) -> SharedString {
    format!("project-{}:{}", place.machine, place.path.display()).into()
}

/// The element ID of a project's row on a machine without it, named for its
/// checkout `place` elsewhere: `project-elsewhere-<machine>:<path>`.
fn elsewhere_id(place: &Place) -> SharedString {
    format!(
        "project-elsewhere-{}:{}",
        place.machine,
        place.path.display()
    )
    .into()
}

/// Adds `root`, which landed after a clone or a lookup, to `projects`,
/// unless its machine went or connected anew since `epoch`. Returns whether
/// it is a project now.
fn join(
    projects: &Entity<Projects>,
    workspaces: &Entity<Workspaces>,
    root: &Place,
    epoch: Option<u64>,
    cx: &mut App,
) -> bool {
    let same = epoch.is_some() && workspaces.read(cx).epoch(&root.machine) == epoch;
    if same {
        add(projects, root.clone(), cx);
    }
    same
}

/// Adds `root` to the user's projects.
fn add(projects: &Entity<Projects>, root: Place, cx: &mut App) {
    projects.update(cx, |projects, cx| {
        if projects.add(root) {
            cx.notify();
        }
    });
}

/// Takes `root` off the user's projects.
fn remove(projects: &Entity<Projects>, root: &Place, cx: &mut App) {
    projects.update(cx, |projects, cx| {
        if projects.remove(root) {
            cx.notify();
        }
    });
}

/// Whether `root` can be taken off the user's projects: it is one, as a
/// folder given to a lead's draft needn't be, and not in its machine's clone
/// folder, which keeps it on the list.
fn is_removable(projects: &Entity<Projects>, root: &Place, cx: &App) -> bool {
    let projects = projects.read(cx);
    !projects.is_found(root) && projects.roots().any(|known| known == root)
}

/// The right-click menu of a project row: Remove, which takes `root` off
/// the user's projects, where it can be ([`is_removable`]).
fn with_remove(menu: PopupMenu, projects: &Entity<Projects>, root: &Place, cx: &App) -> PopupMenu {
    if !is_removable(projects, root, cx) {
        return menu;
    }
    let (projects, root) = (projects.clone(), root.clone());
    menu.item(
        PopupMenuItem::new("Remove from list")
            .icon(Icon::new(IconName::Close))
            .on_click(move |_, _, cx| remove(&projects, &root, cx)),
    )
}

impl Render for ProjectPicker {
    /// The project window's content, which the picker draws as the
    /// window's.
    fn render(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        self.render_window(window, cx)
    }
}

/// A project's checkout as the picker weighs it: its index into the
/// workspaces, its machine, its project ([`Workspace::project_key`]), and
/// when it was last used.
#[derive(Clone, Copy)]
struct Candidate<'a> {
    ix: usize,
    machine: &'a MachineId,
    key: &'a str,
    used: i64,
}

impl<'a> Candidate<'a> {
    fn of(ix: usize, workspaces: &'a Workspaces) -> Self {
        let workspace = workspaces.get(ix);
        Self {
            ix,
            machine: workspace.machine(),
            key: workspace.project_key(),
            used: workspaces.last_used_in(workspace.place()),
        }
    }

    /// The checkouts at `ixs`.
    fn all(ixs: &[usize], workspaces: &'a Workspaces) -> Vec<Self> {
        ixs.iter().map(|&ix| Self::of(ix, workspaces)).collect()
    }
}

/// The most recently used of `candidates` that is a checkout of project
/// `key` on `machine`: where a session's draft moves on a machine switch,
/// and where a lead's pick from another machine lands.
fn newest_checkout(key: &str, machine: &MachineId, candidates: &[Candidate<'_>]) -> Option<usize> {
    candidates
        .iter()
        .filter(|candidate| candidate.machine == machine && candidate.key == key)
        .max_by_key(|candidate| candidate.used)
        .map(|candidate| candidate.ix)
}

/// A folder the search names on the chosen machine.
#[derive(Clone, PartialEq)]
struct Folder {
    /// The folder to open in the chooser.
    root: Place,
    /// Its path, with the home directory as `~`.
    shown: SharedString,
}

/// One row of the list.
#[derive(Clone, PartialEq)]
enum Row {
    /// A project's checkout: the index of its folder in the workspaces. On
    /// the draft's machine in a lead's draft; on any in a session's.
    Project(usize),
    /// A lead's draft's project with no checkout on its machine: the index
    /// of its most recently used one, on another.
    Elsewhere(usize),
    /// A typed folder's project, to add.
    Add(Folder),
    /// A lead's pick that the draft's machine lacks: the index of the
    /// checkout it was picked as, on another machine.
    Missing(usize),
    /// What a lead's draft lists first when its machine has none of the
    /// projects.
    NoneHere,
    /// A repository a git URL in the search names, to clone.
    Clone(Source),
}

/// The projects for a searchable [`List`], as a session's draft's window
/// lists them ([`Self::session_rows`]) or a lead's draft
/// ([`Self::lead_rows`]).
struct ProjectList {
    /// The picker it lists for, which acts on a missing pick's Clone.
    picker: WeakEntity<ProjectPicker>,
    workspaces: Entity<Workspaces>,
    projects: Entity<Projects>,
    machines: Entity<Machines>,
    /// The menu open on a project.
    menu: Entity<HeldMenu>,
    /// Each project's index in the workspaces, in the order added.
    known: Vec<usize>,
    /// What the draft picks: where its session starts, which is checked,
    /// its directory's project or No project; or a lead's projects. Its
    /// machine is the one the session runs on, whose checkouts the list
    /// shows and whose folders a typed path names.
    mode: Mode,
    /// A session's draft's project, if it is on the list, which is
    /// checked; none in a lead's draft, whose rows check where its picks
    /// land.
    checked: Option<usize>,
    /// The projects checked in a session's draft's window, in the order
    /// checked: the first is where the session starts, the rest are added.
    /// None until the user checks one, or the window opens on a draft with
    /// added projects.
    checks: Vec<usize>,
    /// The project under the mouse, which shows Remove instead of its age.
    hovered: Option<usize>,
    query: String,
    /// Whether Kit's search field shows its spinner: from a search's start
    /// until [`SPINNER_LINGER`] after it ends.
    searching: bool,
    /// Counts the searches, so only the latest one's end clears
    /// `searching`.
    searches: u64,
    rows: Vec<Row>,
    /// Unix seconds of each listed project's newest session, by workspace
    /// index; 0 with none.
    last_used: Vec<(usize, i64)>,
    /// Unix seconds when the list was last filtered, for ages.
    now: i64,
}

impl ProjectList {
    fn new(
        picker: WeakEntity<ProjectPicker>,
        workspaces: Entity<Workspaces>,
        projects: Entity<Projects>,
        machines: Entity<Machines>,
        mode: Mode,
        cx: &mut App,
    ) -> Self {
        let mut list = Self {
            picker,
            workspaces,
            projects,
            machines,
            menu: cx.new(|_| HeldMenu::default()),
            known: Vec::new(),
            mode,
            checked: None,
            checks: Vec::new(),
            hovered: None,
            query: String::new(),
            searching: false,
            searches: 0,
            rows: Vec::new(),
            last_used: Vec::new(),
            now: 0,
        };
        list.sync(cx);
        list
    }

    /// Where a session's draft starts; `None` in a lead's draft.
    fn start(&self) -> Option<&Pick> {
        match &self.mode {
            Mode::Start(start) => Some(&start.pick),
            Mode::Lead(_) => None,
        }
    }

    /// The other projects a session's draft's session reaches; none in a
    /// lead's draft.
    fn start_added(&self) -> &[usize] {
        match &self.mode {
            Mode::Start(start) => &start.added,
            Mode::Lead(_) => &[],
        }
    }

    /// Where a lead's draft's picks land on its machine; `None` in a
    /// session's draft.
    fn landing(&self, cx: &App) -> Option<Landing> {
        let picks = self.lead()?;
        Some(picks.land(self.workspaces.read(cx), &self.known))
    }

    /// A lead's draft's picks; `None` in a session's draft.
    fn lead(&self) -> Option<&LeadPicks> {
        match &self.mode {
            Mode::Start(_) => None,
            Mode::Lead(picks) => Some(picks),
        }
    }

    /// The machine the draft's session runs on.
    fn machine(&self) -> &MachineId {
        match &self.mode {
            Mode::Start(start) => start.pick.machine(),
            Mode::Lead(picks) => picks.machine(),
        }
    }

    /// Follows the project list: gives each project a workspace, so its
    /// repository is read, then lists them again.
    fn sync(&mut self, cx: &mut App) {
        let roots: Vec<Place> = self.projects.read(cx).roots().cloned().collect();
        self.known = self.workspaces.update(cx, |workspaces, cx| {
            roots
                .iter()
                .map(|root| workspaces.index(root, cx))
                .collect()
        });
        let known = &self.known;
        if let Mode::Lead(picks) = &mut self.mode {
            // One in a clone folder not read yet may still be a project.
            let (projects, workspaces) = (self.projects.read(cx), self.workspaces.read(cx));
            picks.keep(|ix| known.contains(&ix) || projects.may_list(workspaces.get(ix).place()));
        }
        // A session's added projects stay, as its session still reaches
        // them; only the window's checks follow the list.
        self.checks.retain(|ix| known.contains(ix));
        self.refilter(cx);
    }

    /// Whether `url` is cloning to the draft's machine.
    fn clones(&self, url: &str, cx: &App) -> bool {
        Source::new(url).is_some_and(|source| {
            self.projects
                .read(cx)
                .running(self.machine(), &source, cx)
                .is_some()
        })
    }

    /// At most one search offer, above the matching projects. After a
    /// clone lands, the same query selects the checkout instead.
    fn offer(&self, cx: &App) -> Option<Row> {
        let workspaces = self.workspaces.read(cx);
        let machine = self.machine();
        let home = workspaces.home(machine);
        if let Some(typed) =
            Typed::parse(&self.query, home.as_deref(), workspaces.path_style(machine))
        {
            let root = Place::new(machine.clone(), typed.path);
            if let Some(ix) = workspaces
                .find(&[&root])
                .filter(|ix| self.known.contains(ix))
            {
                return Some(Row::Project(ix));
            }
            return Some(Row::Add(Folder {
                shown: crate::workspaces::tilde(&root.path, home.as_deref()).into(),
                root,
            }));
        }
        let source = Source::project(&self.query)?;
        let held = self.known.iter().copied().find(|&ix| {
            let workspace = workspaces.get(ix);
            workspace.machine() == self.machine()
                && workspace
                    .origin()
                    .and_then(Source::new)
                    .is_some_and(|held| held.same_repo(&source))
        });
        Some(held.map_or(Row::Clone(source), Row::Project))
    }

    /// Clone without selecting the row: on a missing pick the row itself
    /// unchecks it, while other rows also clone on Enter or click.
    fn clone_button(&self, row: &str, source: Source, window: &Window, cx: &App) -> Button {
        let cloning = self.clones(&source.url, cx);
        let picker = self.picker.clone();
        let button = Button::new(SharedString::from(format!("{row}-clone")))
            .outline()
            .with_size(TOOL)
            .flex_shrink_0()
            .disabled(cloning)
            .loading(cloning)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(move |_, window, cx| {
                let _ = picker.update(cx, |picker, cx| {
                    picker.clone_repo(source.clone(), window, cx);
                });
            });
        if cloning {
            button.label("Cloning…")
        } else {
            let machine = self.machines.read(cx).label(self.machine());
            let label = SharedString::from(format!("Clone to {machine}"));
            let button = button.icon(gpui_kit::assets::IconName::Download);
            if window.viewport_size().width < window.rem_size() * session::WINDOW_REMS {
                button
                    .label("Clone")
                    .accessibility_label(label.clone())
                    .tooltip(label)
            } else {
                button.label(label)
            }
        }
    }

    /// A spinner and "Cloning…", muted, `project-cloning`.
    fn cloning_tag(cx: &App) -> AnyElement {
        h_flex()
            .id("project-cloning")
            .flex_shrink_0()
            .gap_1()
            .text_xs()
            .text_color(cx.theme().muted_foreground)
            .test_support()
            .child(Spinner::new().xsmall())
            .child("Cloning…")
            .into_any_element()
    }

    /// Unix seconds of the newest session in the project at `ix`; 0 with
    /// none, or before [`Self::refilter`] dates it.
    fn used(&self, ix: usize) -> i64 {
        self.last_used
            .iter()
            .find_map(|&(known, used)| (known == ix).then_some(used))
            .unwrap_or(0)
    }

    /// The checkouts on `machine` of the added projects, the most recently
    /// used of each, leaving out those it lacks, and any that lands on
    /// `own`, where the session starts there, or on another's.
    fn added_on(&self, machine: &MachineId, own: &Place, cx: &App) -> Vec<usize> {
        let workspaces = self.workspaces.read(cx);
        let candidates = Candidate::all(&self.known, workspaces);
        let mut added = Vec::new();
        for &ix in self.start_added() {
            let key = workspaces.get(ix).project_key();
            let Some(there) = newest_checkout(key, machine, &candidates) else {
                continue;
            };
            if workspaces.get(there).place() != own && !added.contains(&there) {
                added.push(there);
            }
        }
        added
    }

    /// The checkout on `machine` of the draft's project, the most recently
    /// used if it has several.
    fn current_source(&self, cx: &App) -> Option<Source> {
        let spaces = self.workspaces.read(cx);
        let ix = spaces.find(&[self.start()?.folder()?])?;
        Source::new(spaces.get(ix).origin()?)
    }

    fn checkout_on(&self, machine: &MachineId, cx: &App) -> Option<Place> {
        let workspaces = self.workspaces.read(cx);
        let draft = workspaces.get(workspaces.find(&[self.start()?.folder()?])?);
        let candidates = Candidate::all(&self.known, workspaces);
        let newest = newest_checkout(draft.project_key(), machine, &candidates)?;
        Some(workspaces.get(newest).place().clone())
    }

    /// The checkouts to list: the user's projects, and the other folders
    /// given to a lead's draft on its machine.
    fn listed(&self, cx: &App) -> Vec<usize> {
        let mut listed = self.known.clone();
        if let Some(picks) = self.lead() {
            let workspaces = self.workspaces.read(cx);
            let here = |ix: &usize| workspaces.get(*ix).machine() == picks.machine();
            listed.extend(picks.given_besides(&self.known).filter(here));
        }
        listed
    }

    /// Lists the projects again, most recently used first, as a session's
    /// draft's window lists them ([`Self::session_rows`]) or a lead's
    /// ([`Self::lead_rows`]), and dates them.
    fn refilter(&mut self, cx: &App) {
        let workspaces = self.workspaces.read(cx);
        let mut order = self.listed(cx);
        self.last_used = order
            .iter()
            .map(|&ix| (ix, workspaces.last_used_in(workspaces.get(ix).place())))
            .collect();
        workspaces.sort_by_use(&mut order);
        self.rows = if self.lead().is_some() {
            self.lead_rows(&order, cx)
        } else {
            self.session_rows(&order, cx)
        };
        self.now = time::now_unix();
    }

    /// A lead's draft's rows, of the checkouts in `order`: what the search
    /// names as a path, then the projects on the draft's machine whose
    /// name or path matches it, then its picks the machine lacks, then the
    /// projects only other machines hold; first, with no search, that the
    /// machine has none.
    fn lead_rows(&mut self, order: &[usize], cx: &App) -> Vec<Row> {
        let workspaces = self.workspaces.read(cx);
        let machine = self.machine().clone();
        let missing = self.landing(cx).map_or_default(|landing| landing.missing());
        // Every checkout here, then for each project with none here its
        // most recently used one elsewhere; a missing pick's row stands for
        // its project.
        let on_machine = |ix: usize| *workspaces.get(ix).machine() == machine;
        let projects_here: HashSet<&str> = order
            .iter()
            .filter(|&&ix| on_machine(ix))
            .map(|&ix| workspaces.get(ix).project_key())
            .collect();
        let mut elsewhere_seen: HashSet<&str> = missing
            .iter()
            .map(|&ix| workspaces.get(ix).project_key())
            .collect();
        let (here, elsewhere): (Vec<usize>, Vec<usize>) = order
            .iter()
            .copied()
            .filter(|&ix| {
                let key = workspaces.get(ix).project_key();
                on_machine(ix) || (!projects_here.contains(key) && elsewhere_seen.insert(key))
            })
            .partition(|&ix| on_machine(ix));
        let none_here = here.is_empty() && self.query.is_empty();
        self.checked = None;
        let query = self.query.as_str();
        let name_matches = |ix: &usize| contains_ignore_case(&workspaces.get(*ix).name, query);
        let matches =
            |ix: &usize| name_matches(ix) || contains_ignore_case(&workspaces.get(*ix).path, query);
        let found = self.offer(cx);
        found
            .iter()
            .cloned()
            .chain(none_here.then_some(Row::NoneHere))
            .chain(
                here.into_iter()
                    .filter(|ix| matches(ix) && found != Some(Row::Project(*ix)))
                    .map(Row::Project),
            )
            // By name only: their paths are on another machine, which a
            // typed path doesn't name.
            .chain(missing.into_iter().filter(name_matches).map(Row::Missing))
            .chain(
                elsewhere
                    .into_iter()
                    .filter(name_matches)
                    .map(Row::Elsewhere),
            )
            .collect()
    }

    /// The row of the draft's project, if it matches the search.
    fn current_row(&self) -> Option<IndexPath> {
        let checked = self.checked?;
        let row = self
            .rows
            .iter()
            .position(|row| matches!(row, Row::Project(ix) if *ix == checked))?;
        Some(IndexPath::default().row(row))
    }

    /// Whether a draft can move to `machine` ([`Presence::takes_drafts`]):
    /// not one asleep or unreachable.
    fn takes_drafts(&self, machine: &MachineId, cx: &App) -> bool {
        self.presence(machine, cx).takes_drafts()
    }

    fn presence(&self, machine: &MachineId, cx: &App) -> Presence {
        let daemon = KnownDaemons::of(machine, cx);
        self.machines.read(cx).presence(machine, daemon.as_ref())
    }

    /// A row for a folder or repository the search names: one line, as a
    /// project's is.
    fn folder_row(icon: Icon, name: SharedString, path: SharedString, cx: &App) -> Div {
        let tile = folder_tile(icon, LINE_TILE_REMS, cx).into_any_element();
        line(tile, name, path, cx)
    }

    /// Keeps which project's row is under the mouse, for
    /// [`Self::age_or_remove`].
    fn track_hover(
        ix: usize,
        cx: &mut Context<'_, ListState<Self>>,
    ) -> impl Fn(&bool, &mut Window, &mut App) + 'static + use<> {
        let list = cx.weak_entity();
        move |hovered: &bool, _: &mut Window, cx: &mut App| {
            let _ = list.update(cx, |list, cx| {
                let this = list.delegate_mut();
                if *hovered {
                    this.hovered = Some(ix);
                } else if this.hovered == Some(ix) {
                    this.hovered = None;
                }
                cx.notify();
            });
        }
    }

    /// Under the mouse, Remove of `size` for a project the user added; else
    /// its age.
    fn age_or_remove(&self, ix: usize, root: &Place, size: Size, cx: &App) -> AnyElement {
        let removable = is_removable(&self.projects, root, cx);
        if removable && self.hovered == Some(ix) {
            let (projects, root) = (self.projects.clone(), root.clone());
            return div()
                // The button acts on the row; it must not also pick it.
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    Button::new("project-remove")
                        .ghost()
                        .with_size(size)
                        .icon(IconName::Close)
                        .accessibility_label("Remove from list")
                        .tooltip("Remove from list")
                        .on_click(move |_, _, cx| remove(&projects, &root, cx)),
                )
                .into_any_element();
        }
        let last_used = self.used(ix);
        div()
            .when(last_used > 0, |this| {
                this.child(time::relative_age(self.now - last_used))
            })
            .into_any_element()
    }

    /// A warning on the row `row_id` of `workspace`, whose folder its machine
    /// couldn't look at, with why on hover; `None` for one it could.
    fn unread_mark(&self, workspace: &Workspace, row_id: &str, cx: &App) -> Option<AnyElement> {
        let mut why = format!("Couldn't read this folder: {}.", workspace.unread()?);
        // A folder found on its machine isn't from another, nor removable.
        if is_removable(&self.projects, workspace.place(), cx) {
            why.push_str(" If it's from another system, remove it from the list.");
        }
        let why = SharedString::from(why);
        let mark = div()
            .id(SharedString::from(format!("{row_id}-unread")))
            .test_support()
            .flex_shrink_0()
            .aria_label(why.clone())
            .tooltip(crate::tooltip::unless_menu(move || {
                Tooltip::new(why.clone()).max_w(rems(UNREAD_TIP_REMS))
            }))
            .child(
                Icon::new(IconName::TriangleAlert)
                    .xsmall()
                    .text_color(cx.theme().warning),
            );
        Some(mark.into_any_element())
    }

    /// A project with no checkout on the lead's draft's machine, on one
    /// line: its checkout `ix` on another machine, which its tag names,
    /// with Clone to the draft's machine for a repository with an origin,
    /// else dimmed.
    fn elsewhere_item(&self, ix: usize, window: &Window, cx: &App) -> ListItem {
        let workspace = self.workspaces.read(cx).get(ix);
        let held = workspace.machine();
        let here = self.machines.read(cx).label(self.machine());
        let row_id = elsewhere_id(workspace.place());
        let trailing = match workspace.origin().and_then(Source::new) {
            Some(source) => self
                .clone_button(&row_id, source, window, cx)
                .into_any_element(),
            None => div()
                .flex_shrink_0()
                .child(format!("Not on {here}"))
                .into_any_element(),
        };
        let tag = self.machine_tag(held, self.presence(held, cx), cx);
        let unread = self.unread_mark(workspace, &row_id, cx);
        let (projects, root) = (self.projects.clone(), workspace.place().clone());
        // In the badges' column, after the checkboxes' room: it has none.
        let tile = h_flex()
            .gap(space::SIBLING)
            .flex_shrink_0()
            .child(div().size(rems(CHECKBOX_REMS)))
            .child(Badge::new(workspace.mark(), rems(LINE_TILE_REMS)))
            .into_any_element();
        ListItem::new(row_id)
            .accessibility_label(workspace.name.clone())
            .child(
                line(tile, workspace.name.clone(), workspace.path.clone(), cx)
                    .when(workspace.origin().is_some(), gpui_kit::Styled::py_0)
                    .when(workspace.origin().is_none(), |this| {
                        this.opacity(UNAVAILABLE_OPACITY)
                    })
                    .child(
                        h_flex()
                            .flex_shrink_0()
                            .gap_2()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .children(unread)
                            .child(tag)
                            .child(trailing),
                    )
                    // Its machine may be gone from the settings, so it can be
                    // removed from here.
                    .held_menu(&self.menu, move |menu, _, cx| {
                        with_remove(menu, &projects, &root, cx)
                    }),
            )
    }
}

impl ListDelegate for ProjectList {
    type Item = ListItem;

    /// Search only offers a destination. Folder reads and clones start
    /// after the person chooses the matching action.
    fn perform_search(
        &mut self,
        query: &str,
        window: &mut Window,
        cx: &mut Context<'_, ListState<Self>>,
    ) -> Task<()> {
        query.clone_into(&mut self.query);
        self.searching = true;
        self.searches += 1;
        let search = self.searches;
        self.refilter(cx);
        cx.spawn_in(window, async move |list, cx| {
            let _ = list.update_in(cx, |list, window, cx| {
                let focused = list.focus_handle(cx).is_focused(window);
                if !focused {
                    list.set_selected_index(None, window, cx);
                } else if list.selected_index().is_none() && !list.delegate().rows.is_empty() {
                    list.set_selected_index(Some(IndexPath::default()), window, cx);
                }
                cx.notify();
                // Kit's spinner stays a little after the search, so the
                // window's × waits for it to go.
                cx.spawn(async move |list, cx| {
                    cx.background_executor().timer(SPINNER_LINGER).await;
                    let _ = list.update(cx, |list, cx| {
                        let this = list.delegate_mut();
                        if this.searches == search {
                            this.searching = false;
                            cx.notify();
                        }
                    });
                })
                .detach();
            });
        })
    }

    fn items_count(&self, _: usize, _: &App) -> usize {
        self.rows.len()
    }

    fn render_item(
        &mut self,
        ix: IndexPath,
        window: &mut Window,
        cx: &mut Context<'_, ListState<Self>>,
    ) -> Option<ListItem> {
        let radius = cx.theme().radius;
        let item = match self.rows.get(ix.row)? {
            Row::Add(folder) => ListItem::new("project-typed")
                .accessibility_label(folder.shown.clone())
                .child(Self::folder_row(
                    Icon::new(IconName::Plus),
                    format!("Add {}…", repo::folder_name(&folder.root.path)).into(),
                    folder.shown.clone(),
                    cx,
                )),
            Row::Project(project) => self.line_item(*project, window, cx),
            Row::Elsewhere(project) => self.elsewhere_item(*project, window, cx),
            Row::Missing(pick) => self.missing_item(*pick, window, cx),
            Row::NoneHere => self.none_here_item(cx),
            Row::Clone(source) => ListItem::new("project-clone-url")
                .accessibility_label(format!("Clone {}…", self.query))
                .child(
                    Self::folder_row(
                        Icon::new(gpui_kit::assets::IconName::Download),
                        format!("Clone {}…", self.query).into(),
                        source.url.clone().into(),
                        cx,
                    )
                    .when(self.clones(&source.url, cx), |row| {
                        row.child(Self::cloning_tag(cx))
                    }),
                ),
        };
        Some(item.rounded(radius))
    }

    fn render_empty(
        &mut self,
        _: &mut Window,
        cx: &mut Context<'_, ListState<Self>>,
    ) -> impl IntoElement {
        // The window opens only with a project to list, so only a search
        // empties it.
        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .gap_1()
            .text_sm()
            .text_color(cx.theme().muted_foreground)
            .child("No matching projects")
    }

    fn set_selected_index(
        &mut self,
        _: Option<IndexPath>,
        _: &mut Window,
        _: &mut Context<'_, ListState<Self>>,
    ) {
        // ListState keeps the selection; rows read it when it renders them.
    }
}

/// How a project window's checkbox is colored: as Kit's, or in amber for
/// a lead's pick its machine lacks.
#[derive(Clone, Copy)]
enum Tone {
    Plain,
    Warning,
}

/// A [`checkbox`]'s side, in rems, which a row without one keeps room for.
const CHECKBOX_REMS: f32 = 1.;

/// The most a [`checkbox`]'s corners round, as Kit's `Checkbox` caps them.
#[expect(
    clippy::disallowed_methods,
    reason = "Kit's Checkbox caps its radius in pixels (gpui-component's `checkbox.rs`)"
)]
const CHECKBOX_RADIUS: Pixels = px(4.);

/// A project window's checkbox, drawn as Kit's `Checkbox` indicator is:
/// Kit's is a control with focus of its own, which a click would take
/// from the search, and has no amber.
fn checkbox(toggled: Toggled, tone: Tone, cx: &App) -> impl IntoElement {
    let theme = cx.theme();
    let fill = match tone {
        Tone::Plain => theme.primary,
        Tone::Warning => theme.warning,
    };
    let checked = toggled == Toggled::True;
    h_flex()
        .flex_shrink_0()
        .size(rems(CHECKBOX_REMS))
        .justify_center()
        .border_1()
        .rounded(theme.radius.min(CHECKBOX_RADIUS))
        .map(|this| {
            if checked {
                this.border_color(fill).bg(fill).child(
                    Icon::new(IconName::Check)
                        .xsmall()
                        .text_color(theme.primary_foreground),
                )
            } else {
                this.border_color(theme.input).bg(theme.input_background())
            }
        })
}

/// The widest [`ProjectList::unread_mark`]'s tooltip gets, in rems: under
/// half of rho-ui's narrowest window, 720 px, at a 16 px rem, so it fits
/// beside the pointer.
const UNREAD_TIP_REMS: f32 = 20.;

/// Tile side shared by project badges and folder tiles in picker rows.
const TILE_REMS: f32 = 1.75;
/// Tile side in the project window's one-line rows: 20 px at a 16 px rem,
/// the height of the `text_sm` line it sits on.
const LINE_TILE_REMS: f32 = 1.25;
/// A project's row: its badge, its name, and under it its path, with the
/// home directory as `~`. Callers add what goes on the right. Both lists
/// of the added directories' popover draw the same.
pub(crate) fn project_row(workspace: &Workspace, cx: &App) -> Div {
    row(
        Badge::new(workspace.mark(), rems(TILE_REMS)).into_any_element(),
        workspace.name.clone(),
        div().truncate().child(workspace.path.clone()),
        cx,
    )
}

/// One line of the project window: a tile, the name, and after it the
/// path, muted. Callers add what goes on the right.
fn line(tile: gpui_kit::AnyElement, name: SharedString, path: SharedString, cx: &App) -> Div {
    h_flex()
        .w_full()
        .gap(space::SIBLING)
        .py_0p5()
        .child(tile)
        // Whole beside any path, and cut only once it fills the line itself.
        .child(Label::new(name).text_sm().min_w_0().truncate())
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(path),
        )
}

/// One two-line row: a tile, the name, and under it the path. Callers add
/// what goes on the right.
fn row(tile: gpui_kit::AnyElement, name: SharedString, path: impl IntoElement, cx: &App) -> Div {
    let muted = cx.theme().muted_foreground;
    h_flex()
        .w_full()
        .gap(space::SIBLING)
        .py_0p5()
        .child(tile)
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(Label::new(name).text_sm().truncate())
                .child(div().text_xs().text_color(muted).child(path)),
        )
}

/// `icon` in a tile matching the size, corner radius, and border of a
/// project badge `side` rems wide.
fn folder_tile(icon: Icon, side: f32, cx: &App) -> impl IntoElement {
    let side = rems(side);
    let theme = cx.theme();
    h_flex()
        .flex_shrink_0()
        .size(side)
        .justify_center()
        .rounded(Badge::corner(side))
        .border_1()
        .border_color(theme.border)
        .bg(theme.secondary)
        .child(icon.small().text_color(theme.muted_foreground))
}
