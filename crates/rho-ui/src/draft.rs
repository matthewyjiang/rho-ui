//! A new session before its first message: a title bar, and a composer with
//! the session's settings. The app opens the session as soon as the draft
//! appears, so the model, reasoning and mode can be set before the first
//! message. rho writes no file for a session until its first prompt, and a
//! draft stops following its session when it goes away unused, which lets
//! the daemon discard it, so an unused New session leaves nothing behind in
//! the sidebar or in rho. One left with a message in its composer stays,
//! session and all: the sidebar lists it at the top until it is sent or
//! discarded.
//!
//! A session's draft is a clean page: over the composer, the question
//! "What should we build in <project>?" with a way out to No project under
//! it, and under the composer one quiet row naming the machine, whether
//! the session works in the project's checkout or in a new git worktree
//! that rho adds for it, and the mode. Its [`ProjectPicker`] lists the
//! user's projects in a window over the page, which New session opens
//! ([`DraftView::choose_project`]), as the title bar's project does. A
//! session's directory is fixed when it opens, so a move lets the open
//! session go and opens another in the new directory.
//!
//! A session's directory and runtime are fixed when it opens, so the draft
//! opens another for a move, as [`DraftView::open_with`] says: it keeps the
//! options of the runtime's agent picked in the draft (Devin's platform)
//! while the runtime stays, and the mode the draft shows, which Devin, say,
//! needs to be Bypass. Refused by Devin for another mode, the draft goes
//! back to the runtime it was on and offers Devin in Bypass
//! ([`DraftView::use_in_bypass`]).
//!
//! The draft's own session always works in the checkout: it holds the
//! settings while the user writes. A worktree is made only when the first
//! message goes: the app then opens a session in a new worktree, gives it
//! the draft's settings and its choice for the sessions it starts, and
//! sends the message there, so choosing New worktree and back leaves no
//! worktree behind.
//!
//! The picker's No project moves a session's draft to no project: its own
//! session works in the scratch root, and the first message starts a
//! session in a scratch folder of its own, named from the message, in its
//! checkout (see [`crate::no_project`]).
//!
//! A lead's draft ([`Kind::Lead`]) starts in no project: its session is a
//! lead in the leads root (see [`crate::no_project`]) of the machine its
//! picker chose, with the lead agent's settings, and the draft shows no
//! folder until that session is open. Its picker checks the projects the
//! lead will work in instead ([`ProjectPicker::for_lead`]), kept in the
//! picker, not on that session, which is not the lead's; another machine
//! moves the draft's session there, as a session's draft's does. The title
//! bar names the picks the lead will reach. The first message starts the
//! lead in a folder of its own, named from the message, the same way,
//! reaching those projects; a pick its machine lacks stays out. One that
//! continues a lead ([`DraftView::continue_lead`]) starts in that lead's
//! folder instead, where its brief is.
//!
//! A draft with a message comes back in the next run ([`unsent`]).

mod unsent;

pub(crate) use unsent::SavedDraft;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    input::InputEvent,
    v_flex, ActiveTheme as _, Icon, Sizable as _, WindowExt as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, rems, AnyElement, App, AppContext as _, Context, Entity, EventEmitter, FocusHandle,
    Focusable as _, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Task, Window,
};
use rho_ui_core::{
    Attached, Capability, Checkout, Daemon, DaemonError, HookTrust, Kind, MissingHook, ModelRef,
    OpenWith, PermissionMode, Prompt, ReasoningLevel, Runtime, Session, SessionOptions,
    SessionUpdate, StartedSessionDefaults,
};
use serde::{Deserialize, Serialize};

use crate::design::{problem_line, quiet, space, Notice, Tone, CONTENT_WIDTH};
use crate::{
    auths::Auths,
    composer::{self, Composer, ComposerMode, ComposerState},
    configured::Configured,
    folders::ReadError,
    machines::{MachineId, Machines, Place, SessionKey},
    missing_hooks::{self, Says},
    no_project::Root,
    onboarding::{self, StuckAgents},
    project_picker::{Pick, PickerEvent, ProjectPicker, Start},
    project_stack::{self, session_projects},
    projects::Projects,
    rho_settings::{LeadsRunOn, Model, RhoSettings},
    session_list::{NEW_LEAD, NEW_SESSION},
    session_settings::{
        Asker, Availability, InstallNotice, Installed, NeedsBypass, Scope, SessionSettings,
        SettingsEvent,
    },
    sign_in::SignInSlot,
    title_bar::TitleBar,
    unsent::Message,
    view_focus::ViewFocus,
    window_fit,
    workspaces::{reads_here, WorkspaceRef, Workspaces},
};

/// The question over a session's draft's composer, in rems: 26 px at a
/// 16 px rem, as the approved New session mock draws it, between Kit's
/// `text_2xl` (1.5) and `text_3xl` (1.875).
const HEADLINE_REMS: f32 = 1.625;

/// How far up from the middle the page's question and composer sit, in
/// rems: with the page's padding, the approved mock's 6 rem under them, a
/// little above center, where the eye starts. It gives way in a short page.
const PAGE_LIFT_REMS: f32 = 5.;

/// What the draft asks of the app.
pub(crate) enum DraftEvent {
    /// Show `session`, the one the draft opened, and send `prompt` as its
    /// first.
    Start {
        session: Box<Session>,
        prompt: Prompt,
    },
    /// Open a session of its own for the first message, `prompt`: in a new
    /// worktree of the draft's directory, or for a lead's draft, a lead in
    /// a folder named from it, reaching the projects picked. Give it
    /// `settings`, the draft session's own and its choice for the sessions
    /// it starts, then show it and send `prompt` as its first.
    /// [`DraftView::launch_failed`] says it couldn't.
    StartIn {
        settings: Rc<DraftSettings>,
        prompt: Prompt,
    },
    /// Open a session in the draft's directory: the first failed, or the
    /// project changed.
    OpenSession,
    /// Set the draft's machine up again: its rho has no model, and the
    /// session failed to open.
    OpenSetup,
}

/// What a draft was set to, for the session that takes over from it: what
/// runs it, its session's own settings, and its choice for the sessions it
/// starts.
pub(crate) struct DraftSettings {
    runtime: Runtime,
    options: Option<SessionOptions>,
    started: Option<StartedSessionDefaults>,
}

impl DraftSettings {
    /// Gives `session`, just opened on the draft's runtime, these settings.
    ///
    /// # Errors
    ///
    /// Fails if the daemon refuses one or the connection is gone; those
    /// given before it stay.
    pub(crate) async fn give(
        &self,
        daemon: &Daemon,
        session: &mut Session,
    ) -> Result<(), DaemonError> {
        if let (Some(wanted), Some(current)) = (&self.options, session.options().cloned()) {
            let options = daemon.match_options(session.id(), wanted, current).await?;
            session.set_options(options);
        }
        if let Some(wanted) = &self.started {
            let current = StartedSessionDefaults::of_new(session.agent(), self.runtime);
            daemon
                .match_started_session_defaults(session.id(), &current, wanted)
                .await?;
        }
        Ok(())
    }
}

/// The lead that a draft goes on from, as its runtime lost its
/// conversation: the new one works in its folder, where its brief is.
pub(crate) struct Continued {
    pub(crate) folder: Place,
    /// What it ran on, or the draft did as it left the folder's machine,
    /// where the next session opens on it.
    pub(crate) runtime: Runtime,
    /// The mode, likewise: the machine's own may be one the runtime can't
    /// run.
    pub(crate) mode: Option<PermissionMode>,
}

#[derive(PartialEq, Eq)]
struct Destination {
    cloning: Option<gpui_kit::EntityId>,
    checkout: Checkout,
    projects: Vec<PathBuf>,
    selection: u64,
}

/// The draft's session.
enum SessionState {
    /// The app is opening it.
    Opening,
    Open {
        daemon: Box<Daemon>,
        session: Box<Session>,
        /// Whether the session trusts its project's hooks, fixed as it
        /// opened; `None` if the machine's settings couldn't be read then.
        hook_trust: Option<HookTrust>,
        settings: Entity<SessionSettings>,
        /// The sign-in its model's auth profile needs, while it is signed
        /// out.
        sign_in: Box<SignInSlot>,
        _subscription: Subscription,
    },
    /// As an earlier run left it, until it is shown
    /// ([`DraftView::wake`]).
    Asleep(Box<(SavedDraft, Message)>),
    /// Opening failed; `DraftView::error` says why.
    Failed,
    /// Handed to the app with the first message.
    Started,
}

pub(crate) struct DraftView {
    kind: Kind,
    /// A session's draft's moves it between projects and checkouts, or to
    /// no project; a lead's picks the projects the lead works in.
    picker: Entity<ProjectPicker>,
    /// Where the session will work: in no project, the root its session
    /// opened in, with no path before that.
    cwd: Place,
    machines: Entity<Machines>,
    /// Every machine's sign-ins, for the session's.
    auths: Entity<Auths>,
    /// Every machine's rho settings, for the model the sessions its
    /// session starts take by default; see [`Self::with_rho_settings`].
    rho_settings: Option<Entity<RhoSettings>>,
    /// The hooks its first message's session would run without, by the
    /// hooks files as last read; `None` before that.
    missing_hooks: Option<Vec<MissingHook>>,
    /// The missing hooks the notice was closed on: others bring it back.
    closed_missing: Vec<MissingHook>,
    hooks_read: Task<()>,
    workspaces: Entity<Workspaces>,
    /// `cwd`'s; `None` in no project until its session opens.
    workspace: Option<WorkspaceRef>,
    composer: Entity<ComposerState>,
    state: SessionState,
    /// Counts the sessions the draft asked the app to open; only the
    /// latest is wanted.
    request: u64,
    /// A send waiting for the draft session's attach, its replay when
    /// copying settings to another session, or an outstanding settings
    /// change. A refused change drops it.
    queued: Option<(Prompt, Destination)>,
    /// The first message went to the app to start in a session of its own
    /// ([`DraftEvent::StartIn`]).
    launching: Option<(Destination, Rc<DraftSettings>)>,
    /// Whether the send under way goes to the project's checkout itself,
    /// whichever checkout the user last chose: the creator New agent…
    /// starts writes a project's agent where the Agents page reads it.
    /// A send that doesn't go out drops it.
    in_checkout: bool,
    /// Why opening the session, or a settings change, failed.
    error: Option<Trouble>,
    /// What runs the draft's session, which a model of another runtime in
    /// its picker changes: until something picked one, what its machine
    /// starts sessions on ([`Self::settle_runtime`]).
    runtime: Runtime,
    /// Whether `runtime` was picked for the draft.
    runtime_picked: bool,
    /// The lead that a lead's draft goes on from.
    continued: Option<Continued>,
    /// Whether the draft's message is one of rho's own commands, which no
    /// agent runs ([`Self::agents`]).
    rho_command: bool,
    /// What was picked with `runtime`, for the session that opens there.
    picked: Picked,
    /// The runtime of the session that was open before a move to another,
    /// or for a lead's draft that moved to another machine, what that one
    /// starts leads on, until the session on the other opens: a refused
    /// open goes back to it.
    fallback: Option<Runtime>,
    /// Why the runtime the draft moved to refused to open, to show once the
    /// session on its `fallback` opens.
    refused: Option<Trouble>,
    /// What the session the draft let go for a move was set to, for the
    /// one opened in its place ([`Self::open_with`]).
    kept: Kept,
    /// The settings an earlier run left, or a session whose trust in its
    /// project's hooks was out of date ([`Self::send`]), for the draft's
    /// next session to take whole.
    restored: Option<Kept>,
    /// The mode the machine's rho opens a session in when none is asked
    /// for, as the last session the draft opened so said; `None` until one
    /// has.
    default_mode: Option<PermissionMode>,
    focus: ViewFocus,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<DraftEvent> for DraftView {}

impl DraftView {
    /// A draft for a session in `start`, which the user can move to any of
    /// `projects`, on any of `machines`.
    pub(crate) fn new(
        (start, recovered): (Pick, Option<Entity<ComposerState>>),
        workspaces: &Entity<Workspaces>,
        projects: &Entity<Projects>,
        machines: &Entity<Machines>,
        auths: Entity<Auths>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        let cwd = start.cwd();
        let picker =
            cx.new(|cx| ProjectPicker::new(workspaces, projects, machines, start, window, cx));
        Self::with_picker(
            picker,
            (cwd, recovered),
            workspaces,
            machines,
            auths,
            window,
            cx,
        )
    }

    /// A lead's draft on `machine`, whose session opens in the leads root
    /// there, and which offers `projects` for the lead to work in; see
    /// [`Self::new`].
    pub(crate) fn new_lead(
        machine: MachineId,
        workspaces: &Entity<Workspaces>,
        projects: &Entity<Projects>,
        machines: &Entity<Machines>,
        auths: Entity<Auths>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        let picker = cx.new(|cx| {
            ProjectPicker::for_lead(workspaces, projects, machines, machine.clone(), window, cx)
        });
        let cwd = Place::new(machine, PathBuf::new());
        Self::with_picker(picker, (cwd, None), workspaces, machines, auths, window, cx)
    }

    /// A draft in `cwd` with `picker`, which says whether it is a
    /// session's or a lead's: [`Self::new`] and [`Self::new_lead`].
    /// Names `Default` for the sessions its session starts after the model
    /// rho's config names, as `rho_settings` keeps it.
    /// They also say whether the machine's rho has a model.
    pub(crate) fn with_rho_settings(
        mut self,
        rho_settings: Entity<RhoSettings>,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        cx.observe(&rho_settings, |_, _, cx| cx.notify()).detach();
        self.rho_settings = Some(rho_settings);
        self
    }

    /// Reads which hooks a session would run without again as a hooks file
    /// is changed in Settings, which reads them into `configured`.
    pub(crate) fn with_hooks(
        self,
        configured: &Entity<Configured>,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        cx.observe(configured, |this, _, cx| {
            this.recheck_missing_hooks(cx);
        })
        .detach();
        self
    }

    /// A fresh session can lose a hook since the last read, even when
    /// the draft's own session loaded them all.
    pub(crate) fn recheck_missing_hooks(&mut self, cx: &mut Context<'_, Self>) {
        let (own, outdated) = self.session_choice(self.checkout(cx), cx);
        if !own || outdated || !self.shown_missing_hooks(cx).is_empty() {
            self.read_hooks(cx);
        }
    }

    /// Reads which hooks a session opened now where the draft works would
    /// run without.
    fn read_hooks(&mut self, cx: &mut Context<'_, Self>) {
        let SessionState::Open { daemon, .. } = &self.state else {
            return;
        };
        if !daemon.says_missing_hooks() {
            return;
        }
        let daemon = daemon.clone();
        // A lead, or a session in no project, works in a folder of its own,
        // which has no hooks file.
        let in_project = self.kind == Kind::Session && !self.in_no_project(cx);
        let workspace = in_project.then(|| self.cwd.path.clone());
        self.hooks_read = cx.spawn(async move |this, cx| {
            let Ok(Some(list)) = daemon.configured_hooks(workspace.as_deref()).await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.missing_hooks = Some(missing_hooks::listed(list));
                cx.notify();
            });
        });
    }

    /// Whether the draft uses its own session and whether it must replace it first.
    fn session_choice(&self, checkout: Checkout, cx: &App) -> (bool, bool) {
        let local = self.in_checkout || checkout == Checkout::Local;
        let own = !self.in_no_project(cx) && local;
        // The trust in projects' hooks changed since the draft's session
        // opened, or wasn't known then; or a hook it runs without was fixed.
        let outdated = matches!(
            &self.state,
            SessionState::Open { hook_trust, session, .. }
                if self.hook_trust(cx).is_some_and(|now| *hook_trust != Some(now))
                    || self.missing_hooks.as_ref().is_some_and(|now| {
                        missing_hooks::runs_more(session.missing_hooks(), now)
                    })
        );
        (own, outdated)
    }

    fn shown_missing_hooks(&self, cx: &App) -> &[MissingHook] {
        if let SessionState::Open { session, .. } = &self.state {
            let (own, outdated) = self.session_choice(self.checkout(cx), cx);
            if (own && !outdated) || self.missing_hooks.is_none() {
                return session.missing_hooks();
            }
        }
        self.missing_hooks.as_deref().unwrap_or_default()
    }

    /// The notice of hooks the first message's session would run without.
    fn render_missing_hooks(&self, cx: &Context<'_, Self>) -> Option<AnyElement> {
        let missing = self.shown_missing_hooks(cx);
        let home = self.workspaces.read(cx).home(&self.cwd.machine);
        let says = Says::of(missing, home.as_deref())?;
        if !says.may_block() && self.closed_missing == missing {
            return None;
        }
        let close = Button::new("missing-hooks-close").on_click(cx.listener(|this, _, _, cx| {
            this.closed_missing = this.shown_missing_hooks(cx).to_vec();
            cx.notify();
        }));
        let fix = says.fix(&self.cwd.machine);
        Some(
            says.row(&self.cwd.machine, fix, close, cx)
                .into_any_element(),
        )
    }

    /// Whether a session opened now on its machine trusts its project's
    /// hooks, once known.
    fn hook_trust(&self, cx: &App) -> Option<HookTrust> {
        let settings = self.rho_settings.as_ref()?.read(cx);
        settings.hook_switch(&self.cwd.machine).trust()
    }

    fn with_picker(
        picker: Entity<ProjectPicker>,
        (cwd, recovered): (Place, Option<Entity<ComposerState>>),
        workspaces: &Entity<Workspaces>,
        machines: &Entity<Machines>,
        auths: Entity<Auths>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        let kind = picker.read(cx).kind(cx);
        let remote = machines.read(cx).upload_label(&cwd.machine);
        let composer = if let Some(composer) = recovered {
            composer.update(cx, |composer, cx| composer.restart(remote, cx));
            composer
        } else {
            cx.new(|cx| ComposerState::new(remote, window, cx))
        };
        let input = composer.read(cx).input().clone();
        let mut subscriptions = vec![
            cx.subscribe_in(
                &input,
                window,
                |this, _, event: &InputEvent, _, cx| match event {
                    event if composer::sends(event, cx) => this.send(cx),
                    InputEvent::Change => cx.notify(),
                    _ => {}
                },
            ),
            // Attachments added or removed.
            cx.observe(&composer, |_, _, cx| cx.notify()),
            cx.observe(machines, |this, machines, cx| {
                let remote = machines.read(cx).upload_label(&this.cwd.machine);
                this.composer
                    .update(cx, |composer, cx| composer.set_remote(remote, cx));
                cx.notify();
            }),
            cx.observe(workspaces, |_, _, cx| cx.notify()),
            // An unused session goes with its draft: unfollowed and
            // unsaved, the daemon discards it.
            cx.on_release(|this, cx| {
                let state = std::mem::replace(&mut this.state, SessionState::Started);
                let_go(state, cx);
            }),
        ];
        subscriptions.push(cx.subscribe_in(&picker, window, Self::on_picker_event));
        // Its projects name the draft, in its title bar, page and sidebar
        // row.
        subscriptions.push(cx.observe(&picker, |_, _, cx| cx.notify()));
        let workspace = match kind {
            // None in no project.
            Kind::Session => picker
                .read(cx)
                .current(cx)
                .and_then(Pick::folder)
                .cloned()
                .map(|folder| WorkspaceRef::new(workspaces, &folder, cx)),
            Kind::Lead => {
                composer.update(cx, |composer, cx| {
                    composer.set_hint(Kind::Lead.placeholder().into(), window, cx);
                });
                None
            }
        };
        Self {
            kind,
            picker,
            cwd,
            machines: machines.clone(),
            auths,
            rho_settings: None,
            missing_hooks: None,
            closed_missing: Vec::new(),
            hooks_read: Task::ready(()),
            workspaces: workspaces.clone(),
            workspace,
            composer,
            state: SessionState::Opening,
            request: 0,
            queued: None,
            launching: None,
            in_checkout: false,
            error: None,
            runtime: Runtime::Rho,
            runtime_picked: false,
            continued: None,
            rho_command: false,
            picked: Picked::default(),
            fallback: None,
            refused: None,
            kept: Kept::default(),
            restored: None,
            default_mode: None,
            focus: ViewFocus::new(input, window, cx),
            _subscriptions: subscriptions,
        }
    }

    pub(crate) fn kind(&self) -> Kind {
        self.kind
    }

    /// The runtime the draft's session opens on.
    pub(crate) fn runtime(&self) -> Runtime {
        self.runtime
    }

    /// Has a new lead's draft go on from `lead`, which worked in `projects`,
    /// by index into the workspaces.
    pub(crate) fn continue_lead(
        &mut self,
        lead: Continued,
        projects: Vec<usize>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.continued = Some(lead);
        self.take_continued_mode();
        self.picker
            .update(cx, |picker, cx| picker.give_picks(projects, window, cx));
    }

    /// Whether its lead goes on from another, on whatever machine.
    pub(crate) fn continues(&self) -> bool {
        self.continued.is_some()
    }

    /// The folder its lead continues in, if it goes on from another on the
    /// machine the draft is on.
    pub(crate) fn continued_folder(&self) -> Option<&Path> {
        self.continued_here().map(|lead| &*lead.folder.path)
    }

    fn continued_here(&self) -> Option<&Continued> {
        (self.continued.as_ref()).filter(|lead| lead.folder.machine == self.cwd.machine)
    }

    /// Has the draft's next session open in the mode of the lead it goes on
    /// from, on that one's machine.
    fn take_continued_mode(&mut self) {
        if let Some(mode) = self.continued_here().map(|lead| lead.mode) {
            self.kept.mode = mode;
        }
    }

    /// The root of the folders for sessions in no project that the draft's
    /// session opens in, if it is in no project: a lead's draft's, or a
    /// session's draft moved to No project.
    pub(crate) fn no_project_root(&self, cx: &App) -> Option<Root> {
        match self.kind {
            Kind::Lead => Some(Root::Leads),
            Kind::Session => match self.picker.read(cx).current(cx) {
                Some(Pick::NoProject(_)) => Some(Root::Scratch),
                Some(Pick::Folder(_)) | None => None,
            },
        }
    }

    /// Whether the draft is in no project, as a lead's always is; a new
    /// session doesn't start in its directory.
    pub(crate) fn in_no_project(&self, cx: &App) -> bool {
        self.no_project_root(cx).is_some()
    }

    fn on_picker_event(
        &mut self,
        _: &Entity<ProjectPicker>,
        event: &PickerEvent,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        match event {
            PickerEvent::Picked(start) => self.move_to(start.clone(), window, cx),
            PickerEvent::Machine(machine) => self.move_lead_to(machine.clone(), window, cx),
            PickerEvent::CloneStopped => {
                if self
                    .queued
                    .as_ref()
                    .is_some_and(|(_, at)| at.cloning.is_some())
                {
                    self.queued = None;
                    cx.notify();
                }
            }
            PickerEvent::Cloned(start, operation) => {
                let queued = self.queued.take();
                let send = queued.is_some_and(|(prompt, mut at)| {
                    at.cloning.take() == Some(*operation)
                        && prompt == self.composer.read(cx).prompt(cx)
                        && at == self.destination(cx)
                });
                self.set_start(start.clone(), window, cx);
                if send {
                    self.send(cx);
                }
            }
            PickerEvent::Dismissed => window.focus(&self.focus_target(window, cx), cx),
        }
    }

    pub(crate) fn cwd(&self) -> &Place {
        &self.cwd
    }

    /// The project the draft's session will work in: a session's draft's
    /// directory, none in no project, or the first a lead's draft picked
    /// for its lead, if any.
    pub(crate) fn project(&self, cx: &App) -> Option<Place> {
        match self.kind {
            Kind::Session => (!self.in_no_project(cx)).then(|| self.cwd.clone()),
            Kind::Lead => {
                let first = *self.added_indices(cx).first()?;
                Some(self.workspaces.read(cx).get(first).place().clone())
            }
        }
    }

    /// The draft's workspace's index into the shared table; `None` in no
    /// project until its session opens.
    pub(crate) fn workspace_index(&self) -> Option<usize> {
        self.workspace.as_ref().map(WorkspaceRef::index)
    }

    /// The projects the draft's session will reach besides its own, by
    /// index into the workspaces: those a session's draft added, or those a
    /// lead's draft picked that the lead will reach.
    pub(crate) fn added_indices(&self, cx: &App) -> Vec<usize> {
        self.picker.read(cx).added_projects(cx)
    }

    /// The folders of [`Self::added_indices`], which the session opens
    /// with.
    pub(crate) fn added_dirs(&self, cx: &App) -> Vec<PathBuf> {
        let workspaces = self.workspaces.read(cx);
        self.added_indices(cx)
            .into_iter()
            .map(|ix| workspaces.get(ix).cwd().to_path_buf())
            .collect()
    }

    /// Whether the composer holds a message worth coming back to: more than
    /// whitespace, or an attachment.
    pub(crate) fn has_message(&self, cx: &App) -> bool {
        self.asleep() || self.composer.read(cx).has_message(cx)
    }

    /// The first line of the message with any text, for the sidebar's row.
    pub(crate) fn title(&self, cx: &App) -> Option<SharedString> {
        let text = match &self.state {
            SessionState::Asleep(kept) => kept.1.text.clone().into(),
            _ => self.composer.read(cx).input().read(cx).value(),
        };
        text.lines()
            .map(str::trim)
            .find(|line| !line.is_empty())
            .map(|line| SharedString::from(line.to_owned()))
    }

    /// The view's own focus, in none of its fields: keys typed there reach
    /// nothing, while the app's shortcuts work.
    pub(crate) fn view_focus_handle(&self) -> FocusHandle {
        self.focus.quiet().clone()
    }

    /// Where the keyboard goes when the draft is shown or changed: its
    /// composer, or where a first letter goes on to it
    /// ([`ViewFocus::for_message`]).
    pub(crate) fn focus_target(&self, window: &Window, cx: &App) -> FocusHandle {
        self.focus.for_message(window, cx)
    }

    /// Whether what the user types goes in the message
    /// ([`ViewFocus::on_message`]).
    pub(crate) fn on_message(&self, window: &Window, cx: &App) -> bool {
        self.focus.on_message(window, cx)
    }

    /// Puts the keyboard where a message is written ([`Self::focus_target`])
    /// when the user moves the draft. A dialog keeps the keyboard, and the rest of a
    /// secret reaches nothing ([`crate::view_focus::guard_secret`]).
    fn take_keyboard(&self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if window.has_active_dialog(cx) {
            return;
        }
        window.focus(&self.focus_target(window, cx), cx);
    }

    pub(crate) fn composer_focus_handle(&self, cx: &App) -> FocusHandle {
        self.composer.focus_handle(cx)
    }

    /// The open session, for routing its events here.
    pub(crate) fn session_key(&self) -> Option<SessionKey> {
        match &self.state {
            SessionState::Open { session, .. } => Some(SessionKey::new(
                self.cwd.machine.clone(),
                session.id().clone(),
            )),
            SessionState::Asleep(_)
            | SessionState::Opening
            | SessionState::Failed
            | SessionState::Started => None,
        }
    }

    /// The draft's session once open, for UI tests.
    #[cfg(test)]
    pub(crate) fn session(&self) -> Option<&Session> {
        match &self.state {
            SessionState::Open { session, .. } => Some(session),
            SessionState::Asleep(_)
            | SessionState::Opening
            | SessionState::Failed
            | SessionState::Started => None,
        }
    }

    /// Why the session couldn't start, for UI tests.
    #[cfg(test)]
    pub(crate) fn error(&self) -> Option<&str> {
        self.error
            .as_ref()
            .map(|trouble| trouble.why.message.as_str())
    }

    /// Where the session will work.
    pub(crate) fn checkout(&self, cx: &App) -> Checkout {
        self.picker.read(cx).checkout(cx)
    }

    /// The project row the keyboard is on, for UI tests.
    #[cfg(test)]
    pub(crate) fn selected_project(&self, cx: &App) -> Option<String> {
        self.picker.read(cx).selected_row(cx)
    }

    /// Opens the project window over the draft, as New session, New lead
    /// and the title bar's project do. Closing it gives the keyboard to
    /// [`Self::focus_target`], for the message.
    pub(crate) fn choose_project(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let back = self.focus_target(window, cx);
        self.picker
            .update(cx, |picker, cx| picker.open_window(&back, window, cx));
    }

    /// Moves a session's draft to the project at `root`, as the sidebar's
    /// filter to one project asks of a new session.
    pub(crate) fn move_to_project(
        &mut self,
        root: Place,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let here = self
            .workspace
            .as_ref()
            .map(|workspace| workspace.read(cx).root());
        if self.kind == Kind::Session && here.as_ref() != Some(&root) {
            self.move_to(Start::alone(Pick::Folder(root)), window, cx);
        }
    }

    fn move_to(&mut self, start: Start, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.take_keyboard(window, cx);
        self.set_start(start, window, cx);
    }

    /// Moves the draft to `start`: a directory, or no project, whose root
    /// its session opens in, reaching its added projects too. The session
    /// opened for the old directory goes, unfollowed and unsaved, and the
    /// app opens one in the new; the text in the composer stays. A draft
    /// already sent stays where it is, including one whose worktree is
    /// still being made.
    fn set_start(&mut self, start: Start, window: &mut Window, cx: &mut Context<'_, Self>) {
        let picker = self.picker.clone();
        if picker.read(cx).current_start(cx) == Some(&start) || self.sent() {
            return;
        }
        let cwd = start.pick.cwd();
        let workspace = start
            .pick
            .folder()
            .map(|folder| WorkspaceRef::new(&self.workspaces, folder, cx));
        picker.update(cx, |picker, cx| picker.set_current(start, window, cx));
        self.relocate(cwd, workspace, window, cx);
    }

    /// Moves a lead's draft to `machine`: its session opens in the leads
    /// root there, and its picks land on that machine's checkouts. The
    /// session opened on the old machine goes, unfollowed and unsaved; the
    /// text in the composer stays. A draft already sent stays where it is.
    fn move_lead_to(
        &mut self,
        machine: MachineId,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.take_keyboard(window, cx);
        if self.sent() {
            return;
        }
        self.picker.update(cx, |picker, cx| {
            picker.set_machine(machine.clone(), window, cx);
        });
        self.relocate(Place::new(machine, PathBuf::new()), None, window, cx);
    }

    /// Whether the draft was sent: it starts, or started, where it is.
    fn sent(&self) -> bool {
        self.launching.is_some() || matches!(self.state, SessionState::Started)
    }

    /// Opens the draft's session in `cwd`, in `workspace`, in place of the
    /// one it had, without taking focus from another session.
    /// On another machine it opens on what that
    /// one starts sessions on: the runtime picked here may not run there,
    /// and a rho before 3.10 would ignore it and run its own. A lead's asks
    /// for the one picked, which only a rho that can run it takes
    /// ([`Daemon::new_lead`]), and falls back.
    fn relocate(
        &mut self,
        cwd: Place,
        workspace: Option<WorkspaceRef>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let remote = self.machines.read(cx).upload_label(&cwd.machine);
        self.composer
            .update(cx, |composer, cx| composer.set_remote(remote, cx));
        let moved = cwd.machine != self.cwd.machine;
        let mut taken = moved.then(|| self.runtime_to_take(cx)).flatten();
        if moved {
            let mode = self.shown(cx).mode;
            let here = &self.cwd.machine;
            if let Some(lead) =
                (self.continued.as_mut()).filter(|lead| lead.folder.machine == *here)
            {
                lead.runtime = self.runtime;
                lead.mode = mode;
            }
            self.set_runtime(Runtime::Rho, window, cx);
            self.runtime_picked = false;
            self.picked = Picked::default();
            self.default_mode = None;
            // Another machine's rho opens in its own mode: what this one's
            // session was set to stays here.
            self.let_session_go(cx);
            self.kept = Kept::default();
            self.restored = None;
        }
        self.cwd = cwd;
        self.workspace = workspace;
        self.fallback = None;
        if moved {
            self.take_continued_mode();
            // A machine between may have run no lead there.
            let back = self
                .continued_here()
                .and_then(|lead| lead.runtime.external());
            taken = taken.or(back.map(|runtime| (runtime, None)));
        }
        if let Some((runtime, model)) = taken {
            self.fallback = Some(self.starts_on(cx)).filter(|there| *there != runtime);
            self.pick_runtime(runtime, window, cx);
            self.picked.model = model;
        }
        self.replace_session(cx);
    }

    /// The runtime picked for a lead's draft, with its model, which it asks
    /// another machine for as it moves there.
    fn runtime_to_take(&self, cx: &App) -> Option<(Runtime, Option<ModelRef>)> {
        let picked = self.kind == Kind::Lead && self.runtime_picked;
        let runtime = self.runtime.external().filter(|_| picked)?;
        let shown = Some(self.shown(cx)).filter(|shown| shown.runtime == runtime);
        let model = self.picked.model.clone();
        Some((runtime, model.or_else(|| shown?.model)))
    }

    /// Lets the open session go, unfollowed and unsaved, and asks the app
    /// for one in the draft's directory.
    fn replace_session(&mut self, cx: &mut Context<'_, Self>) {
        self.queued = None;
        self.let_session_go(cx);
        self.error = None;
        self.refused = None;
        self.reopen(cx);
        cx.notify();
    }

    /// Lets the open session go, unfollowed and unsaved, keeping what it
    /// was set to for the session opened in its place: every way the
    /// draft's session ends but its start goes through here.
    fn let_session_go(&mut self, cx: &mut Context<'_, Self>) {
        if self.asleep() {
            return;
        }
        if let SessionState::Open { settings, .. } = &self.state {
            self.kept = Kept::of(settings.read(cx));
        }
        self.missing_hooks = None;
        self.hooks_read = Task::ready(());
        let_go(
            std::mem::replace(&mut self.state, SessionState::Opening),
            cx,
        );
    }

    /// The draft's directory, and which of its requests to open a session
    /// there this is, for [`Self::awaits`].
    pub(crate) fn request(&self) -> (Place, u64) {
        (self.cwd.clone(), self.request)
    }

    /// Whether the draft still waits for its first message to start in a
    /// session of its own.
    pub(crate) fn launching(&self, ticket: &Rc<DraftSettings>) -> bool {
        self.launching
            .as_ref()
            .is_some_and(|(_, current)| Rc::ptr_eq(current, ticket))
    }

    fn destination(&self, cx: &App) -> Destination {
        Destination {
            cloning: self.picker.read(cx).pending_clone(cx),
            checkout: self.picker.read(cx).checkout(cx),
            projects: self.added_dirs(cx),
            selection: self.composer.read(cx).selection(),
        }
    }

    /// The user can remove cards or change project picks while the new
    /// session is opening. Never dispatch the superseded selection.
    pub(crate) fn keep_launch(
        &mut self,
        prompt: &Prompt,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> bool {
        let composer = self.composer.read(cx);
        if composer.can_send(cx)
            && composer.prompt(cx) == *prompt
            && self.launching.as_ref().is_some_and(|(destination, saved)| {
                let SessionState::Open {
                    session, settings, ..
                } = &self.state
                else {
                    return false;
                };
                let settings = settings.read(cx);
                *destination == self.destination(cx)
                    && !settings.changing()
                    && session.options() == saved.options.as_ref()
                    && settings.started_picked() == saved.started.as_ref()
            })
        {
            return true;
        }
        self.launch_failed(
            "The message or destination changed. Check it and send again.".to_owned(),
            window,
            cx,
        );
        false
    }

    /// The session of its own couldn't be started; the message stays in
    /// the composer for another try.
    pub(crate) fn launch_failed(
        &mut self,
        why: impl Into<OpenFailed>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.launching = None;
        let model = self.shown(cx).model;
        self.error = Some(self.trouble(why.into(), model, window, cx));
        cx.notify();
    }

    /// The connection to the draft's machine is gone, and with it the
    /// draft's session and any worktree start under way. The message and a
    /// send waiting on it stay; the app asks for a session again.
    pub(crate) fn disconnected(&mut self, cx: &mut Context<'_, Self>) {
        self.let_session_go(cx);
        if !reads_here(&self.cwd.machine)
            && self
                .queued
                .as_ref()
                .is_some_and(|(p, _)| p.attachments().iter().any(crate::composer::by_path))
        {
            self.queued = None;
        }
        self.launching = None;
        self.error = None;
        // It would install over the connection that is gone.
        if let Some(refused) = &mut self.refused {
            refused.install = None;
        }
        cx.notify();
    }

    /// Calls off a send that hasn't gone yet, as the user discarded the
    /// draft; the message stays in the composer.
    pub(crate) fn call_off_send(&mut self, cx: &mut Context<'_, Self>) {
        self.queued = None;
        self.launching = None;
        self.in_checkout = false;
        cx.notify();
    }

    /// The auth profile the draft session's model runs on, once known.
    fn session_auth(&self) -> Option<&str> {
        match &self.state {
            SessionState::Open { session, .. } => session.auth(),
            SessionState::Asleep(_)
            | SessionState::Opening
            | SessionState::Failed
            | SessionState::Started => None,
        }
    }

    /// Whether the draft still waits for the answer to `request`. An
    /// earlier request's session, such as one opened before the project
    /// changed, is not wanted: the app leaves it unfollowed, and the daemon
    /// discards it.
    pub(crate) fn awaits(&self, request: u64) -> bool {
        request == self.request && matches!(self.state, SessionState::Opening)
    }

    /// What a session the app opens for the draft opens with: the draft's
    /// runtime, with the options of its agent the draft's session has, or
    /// had before a move, while that ran on the same runtime, and the mode
    /// picked with the runtime, else the draft's own ([`Self::own_mode`]).
    /// A runtime that can't run the mode, as Devin runs only in Bypass,
    /// refuses the open. On rho's own loop, while the machine's rho has no
    /// model to open a session on, the one just picked, or the one the
    /// draft's session has or had.
    pub(crate) fn open_with(&self, cx: &App) -> OpenWith {
        let shown = self.shown(cx);
        let mode = self.picked.mode.or_else(|| self.own_mode(cx));
        let same_runtime = shown.runtime == self.runtime;
        let runtime_options = if same_runtime {
            shown.runtime_options
        } else {
            BTreeMap::new()
        };
        let model = if self.runtime == Runtime::Rho && self.lacks_model(cx) {
            (self.picked.model.clone()).or(shown.model.filter(|_| same_runtime))
        } else {
            None
        };
        OpenWith {
            runtime: self.runtime,
            mode,
            runtime_options,
            model,
        }
    }

    /// What the draft's session is set to, or was before it was let go.
    fn shown(&self, cx: &App) -> Kept {
        match &self.state {
            SessionState::Open { settings, .. } => Kept::of(settings.read(cx)),
            SessionState::Asleep(_)
            | SessionState::Opening
            | SessionState::Failed
            | SessionState::Started => self.kept.clone(),
        }
    }

    /// The mode the draft shows, where it isn't the one the machine's rho
    /// opens a session in anyway: rho keeps a mode asked for as the
    /// session's own, which no later change to its config moves. One agreed
    /// to for a runtime that hasn't opened isn't the draft's.
    pub(crate) fn own_mode(&self, cx: &App) -> Option<PermissionMode> {
        (self.shown(cx).mode).filter(|mode| Some(*mode) != self.default_mode)
    }

    /// Whether the machine's rho has no conversation model, as far as is
    /// known, so a session on its own loop opens only on one named.
    fn lacks_model(&self, cx: &App) -> bool {
        self.rho_settings.as_ref().is_some_and(|settings| {
            settings.read(cx).conversation_model(&self.cwd.machine) == Model::Unchosen
        })
    }

    /// Has a draft no runtime was picked for open on what its machine
    /// starts sessions on now ([`onboarding::starts_on`]), as the app opens
    /// its session. A message that waits with its session's settings goes to
    /// the runtime they are for.
    pub(crate) fn settle_runtime(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let waits = self.restored.is_some() && self.queued.is_some();
        if self.runtime_picked || self.rho_command || waits {
            return;
        }
        let runtime = self.starts_on(cx);
        if runtime != self.runtime {
            self.set_runtime(runtime, window, cx);
        }
    }

    /// The agents the draft can start on: none for a message that is rho's
    /// command, and at most Claude Code for a lead, where its machine's rho
    /// is known to run leads there.
    pub(crate) fn agents(&self, cx: &App) -> StuckAgents {
        let runs_leads = || {
            (self.rho_settings.as_ref())
                .is_some_and(|settings| runs_leads(&self.cwd.machine, settings.read(cx)))
        };
        match self.kind {
            _ if self.rho_command => StuckAgents::None,
            Kind::Session => StuckAgents::Any,
            Kind::Lead if runs_leads() => StuckAgents::ClaudeCode,
            Kind::Lead => StuckAgents::None,
        }
    }

    /// Whether the draft can start on the agent its machine's setup just
    /// ended with.
    pub(crate) fn takes_agent(&self, cx: &App) -> bool {
        match self.agents(cx) {
            StuckAgents::None => false,
            StuckAgents::ClaudeCode => self.starts_on(cx) == Runtime::ClaudeCode,
            StuckAgents::Any => true,
        }
    }

    /// What the draft's machine starts sessions of its kind on now.
    fn starts_on(&self, cx: &App) -> Runtime {
        self.rho_settings.as_ref().map_or(Runtime::Rho, |settings| {
            starts_on(self.kind, &self.cwd.machine, settings.read(cx), cx)
        })
    }

    /// Asks the app for a session in the draft's directory.
    fn reopen(&mut self, cx: &mut Context<'_, Self>) {
        self.request += 1;
        cx.emit(DraftEvent::OpenSession);
    }

    /// Takes the session the app opened in `dir` with `hook_trust`. A draft
    /// in no project works in `dir`, its root, from then on.
    pub(crate) fn open(
        &mut self,
        daemon: Daemon,
        (session, hook_trust): (Session, Option<HookTrust>),
        dir: PathBuf,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.composer.update(cx, ComposerState::reconnected);
        if dir != self.cwd.path {
            self.cwd.path = dir;
            self.workspace = Some(WorkspaceRef::new(&self.workspaces, &self.cwd, cx));
        }
        // One opened in no mode asked for says the machine's. A mode agreed
        // to answers a refusal of the machine's, so what it was before no
        // longer holds.
        if self.picked.mode.is_some() {
            self.default_mode = None;
        } else if self.open_with(cx).mode.is_none() {
            if let Some(mode) = session.options().and_then(SessionOptions::permission_mode) {
                self.default_mode = Some(mode.current());
            }
        }
        // The daemon may refuse a setting the message was to run with.
        let differs = self.queued.is_some()
            && (self.restored_settings()).is_some_and(|kept| !kept.fits(session.options()));
        let scope = match self.kind {
            Kind::Session => Scope::Draft,
            Kind::Lead => Scope::Lead,
        };
        let picked = std::mem::take(&mut self.picked).model;
        let runtime = self.runtime;
        let rho_settings = self.rho_settings.clone();
        let auths = self.auths.clone();
        let machine = self.cwd.machine.clone();
        let settings = cx.new(|cx| {
            let mut settings = SessionSettings::new(
                daemon.clone(),
                session.id().clone(),
                session.options(),
                scope,
                window,
                cx,
            );
            settings.set_opened_on(runtime, window, cx);
            settings.follow_providers(&auths, machine.clone(), window, cx);
            if let Some(rho_settings) = rho_settings {
                settings.follow_config(&rho_settings, machine, window, cx);
            }
            settings.sync_started(session.started_session_defaults(), window, cx);
            let current = session.options().map(|options| options.model().current());
            if let Some(model) = picked.filter(|model| Some(model) != current) {
                settings.switch(session.switch_to(model), window, cx);
            }
            settings
        });
        let sign_in = Box::new(SignInSlot::new(
            self.auths.clone(),
            self.cwd.machine.clone(),
            Self::session_auth,
            window,
            cx,
        ));
        let subscription = cx.subscribe_in(&settings, window, Self::on_settings_event);
        self.state = SessionState::Open {
            daemon: Box::new(daemon),
            session: Box::new(session),
            hook_trust,
            settings,
            sign_in,
            _subscription: subscription,
        };
        self.fallback = None;
        self.restored = None;
        self.error = self.refused.take();
        if differs {
            self.queued = None;
            self.in_checkout = false;
            let why = "The new session opened with other settings. Check them, then send again.";
            self.error = Some(why.to_owned().into());
        }
        self.read_hooks(cx);
        self.resume_send(cx);
        cx.notify();
    }

    /// The daemon refused to open the session. A draft that moved to
    /// another runtime goes back to the one it was on, and says why, so it
    /// can still start; any other fails.
    pub(crate) fn refuse(
        &mut self,
        why: OpenFailed,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let trouble = self.trouble(why, self.picked.model.clone(), window, cx);
        let Some(runtime) = self.fallback.take() else {
            self.fail_for(trouble, cx);
            return;
        };
        self.set_runtime(runtime, window, cx);
        self.runtime_picked = runtime != self.starts_on(cx);
        self.picked = Picked::default();
        // A message sent meanwhile was for the runtime that refused.
        self.queued = None;
        self.in_checkout = false;
        self.replace_session(cx);
        self.refused = Some(trouble);
    }

    /// What to say of `why` a session on the draft's runtime didn't open,
    /// and the way on, which goes on with `model`.
    fn trouble(
        &self,
        why: OpenFailed,
        model: Option<ModelRef>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Trouble {
        let machine = self.cwd.machine.clone();
        let daemon = (self.rho_settings.as_ref())
            .filter(|_| why.cause == Cause::Refused && self.runtime != Runtime::Rho)
            // An install doesn't make up for a rho too old for the lead.
            .filter(|_| self.agents(cx) != StuckAgents::None)
            .and_then(|settings| settings.read(cx).daemon(&machine));
        let install = daemon.map(|daemon| {
            let runtime = self.runtime;
            let notice =
                cx.new(|cx| InstallNotice::new("draft", runtime, machine, daemon, window, cx));
            let subscriptions = [
                cx.observe(&notice, |_, _, cx| cx.notify()),
                cx.subscribe_in(&notice, window, Self::on_installed),
            ];
            Install {
                notice,
                _subscriptions: subscriptions,
            }
        });
        Trouble {
            why,
            model,
            install,
        }
    }

    /// The runtime that refused the draft's session is installed: a draft
    /// left with no session asks for it again, which sends nothing, and says
    /// anew what is missing still. One with a session on another runtime
    /// keeps that, for the user to pick or send again.
    fn on_installed(
        &mut self,
        notice: &Entity<InstallNotice>,
        event: &Installed,
        _: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if matches!(self.state, SessionState::Failed) {
            self.retry(cx);
        } else if event.runs {
            for trouble in [&mut self.error, &mut self.refused] {
                trouble.take_if(|trouble| trouble.is_told_by(notice));
            }
        }
        cx.notify();
    }

    /// The session couldn't be opened. The text stays; Send tries again.
    pub(crate) fn fail(&mut self, error: String, cx: &mut Context<'_, Self>) {
        self.fail_for(error.into(), cx);
    }

    fn fail_for(&mut self, trouble: Trouble, cx: &mut Context<'_, Self>) {
        if self.asleep() {
            return;
        }
        self.let_session_go(cx);
        self.state = SessionState::Failed;
        self.queued = None;
        self.in_checkout = false;
        self.error = Some(trouble);
        cx.notify();
    }

    /// The machine is set up now, with a model or an agent: a draft whose
    /// session failed, as rho refuses one while it has neither, or is still
    /// to be refused, asks for it again, on what the machine starts
    /// sessions on. It keeps its mode, which rho may refuse there: a
    /// stricter one the user set never loosens by itself.
    pub(crate) fn set_up(&mut self, cx: &mut Context<'_, Self>) {
        if matches!(self.state, SessionState::Failed | SessionState::Opening) {
            self.runtime_picked = false;
            self.picked = Picked::default();
            self.kept.model = None;
            self.retry(cx);
            cx.notify();
        }
    }

    /// Asks again for the session that failed to open.
    fn retry(&mut self, cx: &mut Context<'_, Self>) {
        self.state = SessionState::Opening;
        self.error = None;
        self.reopen(cx);
    }

    /// Records the answer to the open session's attach, and sends a waiting
    /// message. A session nothing follows would be discarded under the
    /// draft, so a failure fails it.
    pub(crate) fn attached(
        &mut self,
        attached: Result<Attached, DaemonError>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        match (attached, &mut self.state) {
            (
                Ok(attached),
                SessionState::Open {
                    session, settings, ..
                },
            ) => {
                session.attached(attached);
                show_open(session, settings, &self.composer, window, cx);
                self.resume_send(cx);
            }
            (Err(error), _) => self.fail(error.to_string(), cx),
            (Ok(_), _) => {}
        }
    }

    pub(crate) fn detached(&mut self) {
        if let SessionState::Open { session, .. } = &mut self.state {
            session.detached();
        }
    }

    /// Applies an event the daemon sent for the open session.
    pub(crate) fn apply(
        &mut self,
        update: SessionUpdate,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if let SessionState::Open {
            session, settings, ..
        } = &mut self.state
        {
            let replaying = session.is_replaying();
            session.apply(update);
            show_open(session, settings, &self.composer, window, cx);
            if replaying && !session.is_replaying() {
                self.resume_send(cx);
            }
        }
    }

    fn on_settings_event(
        &mut self,
        _: &Entity<SessionSettings>,
        event: &SettingsEvent,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        match event {
            SettingsEvent::Changed(options) => {
                self.error = None;
                if let (SessionState::Open { session, .. }, Some(options)) =
                    (&mut self.state, options)
                {
                    session.set_options(options.clone());
                }
                self.resume_send(cx);
            }
            // A message sent meanwhile waits for another Send: the session
            // would run on settings the user didn't pick.
            SettingsEvent::Failed { message, .. } => {
                self.error = Some(message.clone().into());
                self.launching = None;
                self.queued = None;
                self.in_checkout = false;
            }
            SettingsEvent::Runtime { runtime, model } => {
                self.move_to_runtime(*runtime, model.clone(), None, window, cx);
            }
            SettingsEvent::Switch(model) => {
                if let SessionState::Open {
                    session, settings, ..
                } = &self.state
                {
                    let switch = session.switch_to(model.clone());
                    settings.update(cx, |settings, cx| settings.switch(switch, window, cx));
                }
            }
            // A draft's session runs no turn, so holds no switch.
            SettingsEvent::Settled | SettingsEvent::OpenSource(_) => {}
        }
        cx.notify();
    }

    /// Has the draft's session open on `runtime` whatever its machine
    /// starts sessions on, as Start fresh asks of a new draft before it
    /// opens its session.
    pub(crate) fn pick_runtime(
        &mut self,
        runtime: Runtime,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.set_runtime(runtime, window, cx);
        self.runtime_picked = true;
        self.rho_command = false;
    }

    /// Moves the draft to `runtime`, for the session it opens next.
    fn set_runtime(&mut self, runtime: Runtime, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.runtime = runtime;
        if self.kind == Kind::Session {
            let hint = SharedString::from(self.kind.placeholder_on(runtime.external()));
            self.composer
                .update(cx, |composer, cx| composer.set_hint(hint, window, cx));
        }
    }

    /// Opens the draft's session again on `runtime`, then switches it to
    /// `model`, as a move to another directory opens it again: a session's
    /// runtime is fixed once it opens. It opens in `mode`, or without one in
    /// the mode the draft shows. The text in the composer stays. A
    /// draft already sent stays as it is.
    fn move_to_runtime(
        &mut self,
        runtime: Runtime,
        model: Option<ModelRef>,
        mode: Option<PermissionMode>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if self.sent() {
            return;
        }
        if matches!(self.state, SessionState::Open { .. }) && self.runtime != runtime {
            self.fallback = Some(self.runtime);
        }
        self.pick_runtime(runtime, window, cx);
        self.picked = Picked { model, mode };
        self.take_keyboard(window, cx);
        self.replace_session(cx);
    }

    /// The button on the refusal of a runtime that runs in Bypass alone: it
    /// asks, then opens the draft's session on it in Bypass, on `model`.
    fn bypass_button(
        needs: NeedsBypass,
        model: Option<ModelRef>,
        cx: &Context<'_, Self>,
    ) -> Button {
        let draft = cx.entity().downgrade();
        needs.button(Asker::Draft, move |window, cx| {
            let model = model.clone();
            let _ = draft.update(cx, |this, cx| this.use_in_bypass(needs, model, window, cx));
        })
    }

    /// Opens the draft's session on the runtime that `needs` Bypass, in
    /// Bypass. Once that opens, the mode is the draft's: a Rho model picked
    /// later keeps it, as it keeps any mode the draft shows.
    fn use_in_bypass(
        &mut self,
        needs: NeedsBypass,
        model: Option<ModelRef>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let bypass = Some(PermissionMode::Bypass);
        self.move_to_runtime(needs.runtime(), model, bypass, window, cx);
    }

    pub(crate) fn recoverable(&self, cx: &App) -> Option<Entity<ComposerState>> {
        self.composer
            .read(cx)
            .has_upload()
            .then(|| self.composer.clone())
    }

    /// Sends `text`, one of rho's own commands, as the session's first
    /// message, as though the user typed it, once the session is open, in
    /// the project's checkout.
    pub(crate) fn send_command_in_checkout(
        &mut self,
        text: &str,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let input = self.composer.read(cx).input().clone();
        input.update(cx, |input, cx| input.set_value(text.to_owned(), window, cx));
        self.in_checkout = true;
        self.rho_command = true;
        self.send(cx);
    }

    fn resume_send(&mut self, cx: &mut Context<'_, Self>) {
        if self
            .queued
            .as_ref()
            .is_some_and(|(_, to)| to.cloning.is_some())
        {
            return;
        }
        let Some((prompt, destination)) = self.queued.take() else {
            return;
        };
        cx.notify();
        if prompt == self.composer.read(cx).prompt(cx) && destination == self.destination(cx) {
            self.send(cx);
        }
    }

    fn send(&mut self, cx: &mut Context<'_, Self>) {
        if self.queued.is_some() || self.launching.is_some() {
            return;
        }
        let prompt = self.composer.read(cx).prompt(cx);
        if !self.composer.read(cx).can_send(cx) {
            return;
        }
        if self.kind == Kind::Session && self.picker.read(cx).pending_clone(cx).is_some() {
            self.queued = Some((prompt, self.destination(cx)));
            cx.notify();
            return;
        }
        if let SessionState::Open { daemon, .. } = &self.state {
            if !self
                .composer
                .update(cx, |composer, cx| composer.accepts(&prompt, daemon, cx))
            {
                return;
            }
        }
        // In the project's checkout, the draft's own session takes it; in a
        // new worktree, or in no project, a session of its own.
        let destination = self.destination(cx);
        let (own, outdated) = self.session_choice(destination.checkout, cx);
        // A turn in the draft's session must arrive live, after attach.
        // A separate session copies settings from the draft, including
        // defaults for sessions it starts that arrive in the replay.
        let waits = match &self.state {
            SessionState::Open {
                session, settings, ..
            } => {
                let pending = if own && !outdated {
                    session.is_attaching()
                } else {
                    session.is_replaying()
                };
                pending || settings.read(cx).changing()
            }
            SessionState::Asleep(_)
            | SessionState::Opening
            | SessionState::Failed
            | SessionState::Started => false,
        };
        match (
            std::mem::replace(&mut self.state, SessionState::Started),
            own,
        ) {
            (state @ SessionState::Open { .. }, _) if waits => {
                self.state = state;
                self.queued = Some((prompt, destination));
            }
            // The message goes to a session with the trust chosen now, set as
            // this one is.
            (state @ SessionState::Open { .. }, true) if outdated => {
                self.state = state;
                self.replace_session(cx);
                self.restored = Some(self.kept.clone());
                self.queued = Some((prompt, destination));
            }
            (
                SessionState::Open {
                    session, settings, ..
                },
                true,
            ) => {
                self.kept = Kept::of(settings.read(cx));
                cx.emit(DraftEvent::Start { session, prompt });
            }
            // The draft's session stays, with its settings, until the
            // new session takes over.
            (state @ SessionState::Open { .. }, false) => {
                if let SessionState::Open {
                    session, settings, ..
                } = &state
                {
                    let settings = Rc::new(DraftSettings {
                        runtime: self.runtime,
                        options: session.options().cloned(),
                        started: settings.read(cx).started_picked().cloned(),
                    });
                    self.launching = Some((destination, Rc::clone(&settings)));
                    self.error = None;
                    cx.emit(DraftEvent::StartIn { settings, prompt });
                }
                self.state = state;
            }
            (SessionState::Opening, _) => {
                self.state = SessionState::Opening;
                self.queued = Some((prompt, destination));
            }
            (SessionState::Failed, _) => {
                self.queued = Some((prompt, destination));
                self.retry(cx);
            }
            // It wakes as it is shown.
            (state @ SessionState::Asleep(_), _) => self.state = state,
            (SessionState::Started, _) => {}
        }
        cx.notify();
    }
}

/// What a new draft of `kind` on `machine` starts on when no one picked a
/// runtime: as [`onboarding::starts_on`] says for a session, and for a lead,
/// rho's own loop unless that is Claude Code and the machine's rho runs
/// leads on it.
pub(crate) fn starts_on(
    kind: Kind,
    machine: &MachineId,
    settings: &RhoSettings,
    cx: &App,
) -> Runtime {
    match (kind, onboarding::starts_on(machine, settings, cx)) {
        (Kind::Session, runtime) => runtime,
        (Kind::Lead, Runtime::ClaudeCode) if runs_leads(machine, settings) => Runtime::ClaudeCode,
        (Kind::Lead, _) => Runtime::Rho,
    }
}

/// Whether `machine`'s rho is known to run leads on Claude Code.
fn runs_leads(machine: &MachineId, settings: &RhoSettings) -> bool {
    settings.leads_run_on(machine) == LeadsRunOn::ClaudeCode
}

/// Why the app couldn't open a draft's session.
pub(crate) struct OpenFailed {
    message: String,
    cause: Cause,
}

/// What of the failure the draft may offer a way on from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Cause {
    /// The runtime would have opened in Bypass.
    NeedsBypass(NeedsBypass),
    /// The daemon refused for a reason it gives only in words, such as a
    /// program that is missing.
    Refused,
    /// Any other, such as a lost connection.
    Other,
}

impl From<DaemonError> for OpenFailed {
    fn from(error: DaemonError) -> Self {
        let cause = match &error {
            DaemonError::Refused(_) => Cause::Refused,
            _ => NeedsBypass::of(&error).map_or(Cause::Other, Cause::NeedsBypass),
        };
        Self {
            message: error.to_string(),
            cause,
        }
    }
}

impl From<ReadError> for OpenFailed {
    fn from(error: ReadError) -> Self {
        Self {
            message: error.to_string(),
            cause: Cause::Other,
        }
    }
}

impl From<String> for OpenFailed {
    fn from(message: String) -> Self {
        Self {
            message,
            cause: Cause::Other,
        }
    }
}

/// What the draft's alert says went wrong.
struct Trouble {
    why: OpenFailed,
    /// The model to go on with in Bypass, where `why` offers that; `None`
    /// for the runtime's default.
    model: Option<ModelRef>,
    /// Whether installing the runtime helps, where it may.
    install: Option<Install>,
}

/// The install that could open the draft's session.
struct Install {
    notice: Entity<InstallNotice>,
    _subscriptions: [Subscription; 2],
}

impl Trouble {
    /// Whether `notice` is this one's.
    fn is_told_by(&self, notice: &Entity<InstallNotice>) -> bool {
        (self.install.as_ref()).is_some_and(|install| install.notice == *notice)
    }
}

impl From<String> for Trouble {
    fn from(message: String) -> Self {
        Self {
            why: message.into(),
            model: None,
            install: None,
        }
    }
}

/// What was picked with the runtime a draft moved to. The session that
/// opens there takes it; until then the draft's own settings stand.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct Picked {
    /// The model to switch the session to once it opens, unless it opened
    /// on it ([`DraftView::open_with`]); `None` keeps the runtime's default.
    model: Option<ModelRef>,
    /// The mode agreed to for it; `None` opens it in the draft's own.
    mode: Option<PermissionMode>,
}

/// What a draft's session was set to: what a session opened in its place
/// keeps ([`DraftView::open_with`]), and what one opened in a later run
/// does ([`Self::give`]).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Kept {
    /// What ran it.
    runtime: Runtime,
    /// The mode it showed.
    mode: Option<PermissionMode>,
    /// The options of its agent it had, the ones changing included.
    runtime_options: BTreeMap<String, String>,
    /// The model it ran on.
    model: Option<ModelRef>,
    /// The rest only a later run's session takes.
    reasoning: Option<ReasoningLevel>,
    fast_mode: Option<bool>,
    /// What the sessions it starts open with.
    started: Option<StartedSessionDefaults>,
}

impl Kept {
    fn of(settings: &SessionSettings) -> Self {
        Self {
            runtime: settings.runtime(),
            mode: settings.shown_mode(),
            runtime_options: settings.runtime_values().cloned().unwrap_or_default(),
            model: settings.shown_model().cloned(),
            reasoning: settings.shown_reasoning(),
            fast_mode: settings.shown_fast_mode(),
            started: settings.started_picked().cloned(),
        }
    }
}

/// Shows what the open `session` says in its `settings` and `composer`:
/// its options, its runtime's limits, and its commands.
fn show_open(
    session: &Session,
    settings: &Entity<SessionSettings>,
    composer: &Entity<ComposerState>,
    window: &mut Window,
    cx: &mut App,
) {
    settings.update(cx, |settings, cx| {
        settings.sync(session.options(), window, cx);
        settings.set_engine(session.engine(), window, cx);
        settings.set_agent(session.agent(), window, cx);
        settings.sync_started(session.started_session_defaults(), window, cx);
        settings.sync_runtime_options(session.runtime_options(), window, cx);
    });
    let attach_refused = session
        .engine()
        .unavailable(Capability::Attachments)
        .map(|why| SharedString::from(why.to_owned()));
    composer.update(cx, |composer, cx| {
        composer.set_commands(session.commands(), cx);
        composer.set_attach_refused(attach_refused, cx);
    });
}

#[cfg(test)]
impl DraftView {
    /// Whether a message the user sent waits for the session, for UI tests.
    pub(crate) fn waits_to_send(&self) -> bool {
        self.queued.is_some()
    }

    /// The message the composer holds, attachments and all.
    pub(crate) fn composer_prompt(&self, cx: &App) -> Prompt {
        self.composer.read(cx).prompt(cx)
    }
}

/// Lets an unused draft's session go: unfollowed and unsaved, the daemon
/// discards it.
fn let_go(state: SessionState, cx: &mut App) {
    if let SessionState::Open {
        daemon, session, ..
    } = state
    {
        cx.spawn(async move |_| {
            let _ = daemon.detach(session.id()).await;
        })
        .detach();
    }
}

impl DraftView {
    pub(crate) fn has_prompt(&self) -> bool {
        self.queued.is_none()
            && self.launching.is_none()
            && !matches!(self.state, SessionState::Started)
    }
}

impl Render for DraftView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let view = cx.entity().downgrade();
        let mode = if self.has_prompt() {
            ComposerMode::Send
        } else {
            ComposerMode::Starting
        };
        let (settings, sign_in) = match &self.state {
            SessionState::Open {
                settings,
                sign_in,
                session,
                ..
            } => (
                Some(settings.clone()),
                sign_in.card(session.auth(), None, cx),
            ),
            SessionState::Asleep(_)
            | SessionState::Opening
            | SessionState::Failed
            | SessionState::Started => (None, None),
        };
        let mut composer = Composer::new(
            &self.composer,
            mode,
            move |_, cx| {
                let _ = view.update(cx, DraftView::send);
            },
            |_, _| {},
        )
        .on_machine(&self.cwd.machine);
        let needs_setup = matches!(self.state, SessionState::Failed) && self.lacks_model(cx);
        let error = self.error.as_ref().map(|trouble| {
            let bypass = match trouble.why.cause {
                Cause::NeedsBypass(needs) => {
                    Some(Self::bypass_button(needs, trouble.model.clone(), cx))
                }
                Cause::Refused | Cause::Other => None,
            };
            let setup = needs_setup.then(|| {
                Button::new("draft-open-setup")
                    .outline()
                    .small()
                    .label("Open setup")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(DraftEvent::OpenSetup)))
            });
            let beside = bypass.into_iter().chain(setup).collect();
            let notice = Notice::new(
                "draft-error-notice",
                Tone::Error,
                trouble.why.message.clone(),
            )
            .title("Couldn't start the session");
            let notice = match &trouble.install {
                Some(install) => {
                    let install = install.notice.read(cx);
                    install.add_to(notice, beside, Availability::Enabled, cx)
                }
                None => notice.ways(beside),
            };
            notice.into_any_element()
        });
        let missing =
            ProjectPicker::missing_warning(&self.picker, cx).map(IntoElement::into_any_element);
        let hooks = self.render_missing_hooks(cx);
        let waiting = (self.queued.is_some() && self.picker.read(cx).pending_clone(cx).is_some())
            .then(|| {
                div()
                    .text_sm()
                    .child("Waiting for the clone…")
                    .into_any_element()
            });
        let above: Vec<AnyElement> = (error.into_iter())
            .chain(waiting)
            .chain(sign_in)
            .chain(missing)
            .chain(hooks)
            .collect();
        if let Some(settings) = &settings {
            composer =
                composer.trailing(SessionSettings::render_panel_button(settings, window, cx));
        }
        self.render_page(composer, settings.as_ref(), above, window, cx)
            .into_any_element()
    }
}

impl DraftView {
    /// The draft's page: the question over the composer, with its way out
    /// under it, mid-page, and the quiet row under the composer. A lead's
    /// question names its picks.
    fn render_page(
        &self,
        composer: Composer,
        settings: Option<&Entity<SessionSettings>>,
        above: Vec<AnyElement>,
        window: &Window,
        cx: &mut Context<'_, Self>,
    ) -> impl IntoElement {
        let is_strip = window_fit::is_strip(window);
        let own = self.workspace.as_ref().map(|workspace| workspace.read(cx));
        let added = self.added_indices(cx);
        let workspaces = self.workspaces.read(cx);
        let added = added.iter().map(|&ix| workspaces.get(ix));
        let users = self.picker.read(cx).projects().read(cx);
        let (projects, in_project, title) = match self.kind {
            Kind::Session => (
                session_projects(Kind::Session, own, added, Some(users)),
                self.picker.read(cx).in_project(cx),
                NEW_SESSION,
            ),
            Kind::Lead => {
                let picked = session_projects(Kind::Lead, None, added, None);
                let any = !picked.is_empty();
                (picked, any, NEW_LEAD)
            }
        };
        let view = cx.entity().downgrade();
        let machine = self.machines.read(cx).tag(&self.cwd.machine);
        let mut title_bar = TitleBar::new(&projects, title, machine);
        if self.kind == Kind::Session && self.checkout(cx) == Checkout::NewWorktree {
            title_bar = title_bar.in_new_worktree();
        }
        if self.picker.read(cx).has_projects(cx) {
            title_bar = title_bar.on_change_project(move |window, cx| {
                let _ = view.update(cx, |draft, cx| draft.choose_project(window, cx));
            });
        }
        let headline = if in_project {
            format!(
                "What should we build in {}?",
                project_stack::spoken(&projects)
            )
        } else {
            "What should we build?".to_owned()
        };
        let way_out = self.way_out(cx);
        let controls = self
            .picker
            .update(cx, |picker, cx| picker.render_page_controls(cx));
        let mode =
            settings.map(|settings| SessionSettings::render_quiet_mode(settings, window, cx));
        let note = self.picker.read(cx).reach_note(cx).map(|note| {
            div()
                .px_2()
                .child(problem_line("draft-machine-note", note, cx))
        });
        v_flex()
            .id("draft-view")
            .test_support()
            .track_focus(self.focus.quiet())
            .on_any_mouse_down(cx.listener(|this, _, window, cx| this.focus.tapped(window, cx)))
            .size_full()
            .child(self.focus.first_letter())
            .child(title_bar)
            .child(
                v_flex()
                    .id("draft-page")
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .p_4()
                    // Above the keyboard of a phone held on its side there is
                    // room for the composer alone.
                    .when(is_strip, gpui_kit::Styled::py_1)
                    .overflow_y_scroll()
                    .child(crate::brand::landscape(cx))
                    .child(
                        v_flex()
                            .w_full()
                            .max_w(CONTENT_WIDTH)
                            .mx_auto()
                            .gap(space::SIBLING)
                            .when(!is_strip, |this| {
                                this.child(Self::question(headline, way_out))
                            })
                            .children(above)
                            .child(composer)
                            .child(
                                h_flex()
                                    .id("draft-controls")
                                    .gap_1()
                                    .flex_wrap()
                                    .children(controls)
                                    .children(mode),
                            )
                            .children(note),
                    )
                    .child(div().flex_1().min_h_0())
                    .child(div().h(rems(PAGE_LIFT_REMS)).min_h_0()),
            )
    }

    fn question(headline: String, way_out: Button) -> impl IntoElement {
        v_flex()
            .items_center()
            .gap_1()
            .pb_4()
            .child(
                div()
                    .id("draft-headline")
                    .test_support()
                    .aria_label(SharedString::from(headline.clone()))
                    .text_size(rems(HEADLINE_REMS))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_center()
                    .child(headline),
            )
            .child(way_out)
    }

    /// The way out under the page's question: to No project from a
    /// project, back to the project window from none, or with no project
    /// at all yet, Add a project…. A lead's draft clears its picks instead
    /// of going to No project.
    fn way_out(&self, cx: &mut Context<'_, Self>) -> Button {
        let muted = cx.theme().muted_foreground;
        let has_projects = self.picker.read(cx).has_projects(cx);
        let picked = !self.added_indices(cx).is_empty();
        if self.kind == Kind::Lead && picked {
            Button::new("draft-no-project")
                .label("or start without projects")
                .on_click(cx.listener(|this, _, window, cx| {
                    this.picker
                        .update(cx, |picker, cx| picker.clear_picks(window, cx));
                }))
        } else if self.kind == Kind::Session && self.picker.read(cx).in_project(cx) {
            Button::new("draft-no-project")
                .label("or start without a project")
                .on_click(cx.listener(|this, _, window, cx| {
                    let pick = Pick::NoProject(this.cwd.machine.clone());
                    this.move_to(Start::alone(pick), window, cx);
                }))
        } else if has_projects {
            let label = match self.kind {
                Kind::Session => "or pick a project",
                Kind::Lead => "or pick projects",
            };
            Button::new("draft-pick-project")
                .label(label)
                .on_click(cx.listener(|this, _, window, cx| this.choose_project(window, cx)))
        } else {
            Button::new("draft-add-project")
                .icon(Icon::new(Lucide::Plus).text_color(muted))
                .label("Add a project…")
                .on_click(cx.listener(|this, _, window, cx| {
                    this.picker
                        .update(cx, |picker, cx| picker.add_project(window, cx));
                }))
        }
        .custom(quiet(cx))
        .xsmall()
    }
}
