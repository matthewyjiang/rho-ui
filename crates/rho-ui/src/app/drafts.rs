//! Which draft New reuses, which drafts survive leaving, and which can
//! still receive events even though the sidebar no longer lists them.

use gpui_kit::{App, Entity, EntityId, Subscription};
use rho_ui_core::{session_list, Kind, Runtime};

use super::{LaunchDir, Pane};
use crate::{
    composer::ComposerState,
    draft::{self, DraftView, SavedDraft},
    machines::{MachineId, Place, SessionKey},
    no_project::Root,
    project_picker::Pick,
    projects::Projects,
    rho_settings::RhoSettings,
    session_list::DraftRow,
    unsent::DraftId,
    workspaces::Workspaces,
};

pub(super) enum Origin {
    New,
    Restored(DraftId),
    Recovered(Entity<ComposerState>),
}

/// A new session before its first message, with the subscriptions that
/// answer its requests and keep its sidebar row in step.
struct OpenDraft {
    /// Names it across runs.
    id: DraftId,
    view: Entity<DraftView>,
    standing: Standing,
    _subscriptions: [Subscription; 2],
}

/// What becomes of a draft off screen.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Standing {
    /// It hasn't been left yet, and goes once it is, if empty.
    New,
    /// The user left it with a message, so the sidebar lists it.
    Listed,
    /// The user discarded it, and may still undo that ([`super::discarded`]). It
    /// follows its session and its machine's connection meanwhile, so it
    /// comes back as it was.
    Discarded,
}

pub(super) enum Discard {
    Gone,
    Undoable,
}

#[derive(Default)]
pub(super) struct Drafts {
    /// The one left last is at the end. Discarded drafts retain their
    /// position until the notice goes, so undo restores the same order.
    open: Vec<OpenDraft>,
    last_project: Option<Place>,
}

impl Drafts {
    pub(super) fn register(
        &mut self,
        view: Entity<DraftView>,
        restored: Option<DraftId>,
        subscriptions: [Subscription; 2],
    ) {
        let (id, standing) = match restored {
            Some(id) => (id, Standing::Listed),
            None => (DraftId::generate(), Standing::New),
        };
        self.open.push(OpenDraft {
            id,
            view,
            standing,
            _subscriptions: subscriptions,
        });
    }

    pub(super) fn forget_project(&mut self, machine: &MachineId) {
        if self
            .last_project
            .as_ref()
            .is_some_and(|project| project.machine == *machine)
        {
            self.last_project = None;
        }
    }

    pub(super) fn started(
        &mut self,
        draft: &Entity<DraftView>,
        cx: &App,
    ) -> Option<(DraftId, SavedDraft)> {
        // The project, not a worktree the daemon added in it; a session in
        // no project leaves the last one.
        if !draft.read(cx).in_no_project(cx) {
            self.last_project = Some(draft.read(cx).cwd().clone());
        }
        self.id(draft)
            .map(|id| (id.clone(), draft.read(cx).saved(cx)))
    }

    /// The project of the session or draft on screen, else where the last
    /// new session started. A session or draft in no project, a lead's, a
    /// scratch one or a bot's, counts as none.
    fn current_project(&self, pane: &Pane, cx: &App) -> Option<Place> {
        let on_screen = match pane {
            Pane::Session(view) => {
                let view = view.read(cx);
                (!view.in_no_project(cx)).then(|| {
                    let live = view.live();
                    Place::new(live.id.machine, live.cwd)
                })
            }
            Pane::Draft(view) => {
                let draft = view.read(cx);
                (!draft.in_no_project(cx)).then(|| draft.cwd().clone())
            }
            Pane::Empty => None,
        };
        // A session whose bot its machine has yet to name, or a draft an
        // earlier run left, may be in a bot's folder.
        on_screen
            .filter(|place| !session_list::is_in_bot_folder(&place.path))
            .or_else(|| self.last_project.clone())
    }

    /// Where a new session starts: in [`Self::current_project`], else in
    /// the launch directory ([`LaunchDir`]), or in a browser this machine's
    /// home. With no project at all, in no project; a project found in a
    /// clone folder not read yet doesn't count.
    pub(super) fn start(
        &self,
        pane: &Pane,
        launch: &LaunchDir,
        projects: &Entity<Projects>,
        workspaces: &Entity<Workspaces>,
        cx: &App,
    ) -> Pick {
        if let Some(place) = self.current_project(pane, cx) {
            return Pick::Folder(place);
        }
        let local = MachineId::local();
        if projects.read(cx).roots().next().is_none() {
            return Pick::NoProject(local);
        }
        let dir = match launch {
            LaunchDir::Given(dir) => Some(dir.clone()),
            LaunchDir::Default(dir) => dir.clone(),
        };
        match dir.or_else(|| workspaces.read(cx).home(&local)) {
            Some(dir) => Pick::Folder(Place::new(local, dir)),
            None => Pick::NoProject(local),
        }
    }

    /// The user left `draft`. With a message, it stays, listed in the
    /// sidebar as the one left last; without, it goes, and with it its
    /// session.
    pub(super) fn leave(&mut self, draft: &Entity<DraftView>, cx: &App) {
        let Some(ix) = self.position(draft.entity_id()) else {
            return;
        };
        if self.open[ix].standing == Standing::Discarded {
            return;
        }
        let mut open = self.open.remove(ix);
        if draft.read(cx).has_message(cx) {
            open.standing = Standing::Listed;
            self.open.push(open);
        }
    }

    /// `machine`'s drafts.
    pub(super) fn on(&self, machine: &MachineId, cx: &App) -> Vec<Entity<DraftView>> {
        self.open
            .iter()
            .filter(|open| open.view.read(cx).cwd().machine == *machine)
            .map(|open| open.view.clone())
            .collect()
    }

    /// The draft whose session is `id`.
    pub(super) fn with_session(&self, id: &SessionKey, cx: &App) -> Option<Entity<DraftView>> {
        self.open
            .iter()
            .find(|open| open.view.read(cx).session_key().as_ref() == Some(id))
            .map(|open| open.view.clone())
    }

    /// Listed drafts, the one left last on top.
    pub(super) fn rows(&self, cx: &App) -> Vec<DraftRow> {
        self.open
            .iter()
            .rev()
            .filter(|open| open.standing == Standing::Listed)
            .map(|open| {
                let draft = open.view.read(cx);
                DraftRow::new(
                    open.view.entity_id().as_u64(),
                    draft.kind(),
                    draft.cwd().clone(),
                    draft.title(cx).map(|title| title.as_str().into()),
                    draft.workspace_index(),
                    draft.added_indices(cx),
                    draft.runtime().external(),
                )
            })
            .collect()
    }

    fn position(&self, id: EntityId) -> Option<usize> {
        self.open
            .iter()
            .position(|open| open.view.entity_id() == id)
    }

    pub(super) fn discard(&mut self, id: EntityId, cx: &mut App) -> Option<Discard> {
        let ix = self.position(id)?;
        let open = &mut self.open[ix];
        if open.view.read(cx).has_message(cx) {
            open.standing = Standing::Discarded;
            open.view.update(cx, DraftView::call_off_send);
            Some(Discard::Undoable)
        } else {
            self.open.remove(ix);
            Some(Discard::Gone)
        }
    }

    fn discarded(&self, id: EntityId) -> Option<usize> {
        self.position(id)
            .filter(|&ix| self.open[ix].standing == Standing::Discarded)
    }

    pub(super) fn undo(&mut self, id: EntityId) -> Option<Entity<DraftView>> {
        let ix = self.discarded(id)?;
        self.open[ix].standing = Standing::Listed;
        Some(self.open[ix].view.clone())
    }

    pub(super) fn dismiss(&mut self, id: EntityId) {
        if let Some(ix) = self.discarded(id) {
            self.open.remove(ix);
        }
    }

    pub(super) fn drop_discarded(
        &mut self,
        machine: &MachineId,
        cx: &mut App,
        mut dismiss: impl FnMut(EntityId, &mut App),
    ) {
        self.open.retain(|open| {
            let gone = open.standing == Standing::Discarded
                && open.view.read(cx).cwd().machine == *machine;
            if gone {
                dismiss(open.view.entity_id(), cx);
            }
            !gone
        });
    }

    pub(super) fn get(&self, id: EntityId) -> Option<Entity<DraftView>> {
        self.position(id).map(|ix| self.open[ix].view.clone())
    }

    pub(super) fn id(&self, view: &Entity<DraftView>) -> Option<&DraftId> {
        self.open
            .iter()
            .find(|open| open.view == *view)
            .map(|open| &open.id)
    }

    pub(super) fn in_tab(&self, id: &str) -> Option<EntityId> {
        self.open
            .iter()
            .find(|open| open.id.as_str() == id)
            .map(|open| open.view.entity_id())
    }

    /// Discard takes a draft out of persistence immediately; undo puts it back.
    pub(super) fn kept(&self) -> impl Iterator<Item = (&DraftId, &Entity<DraftView>)> {
        self.open
            .iter()
            .filter(|open| open.standing != Standing::Discarded)
            .map(|open| (&open.id, &open.view))
    }

    pub(super) fn sending(&self, cx: &App) -> bool {
        self.open.iter().any(|open| open.view.read(cx).sending())
    }

    pub(super) fn remove(&mut self, gone: &[Entity<DraftView>]) {
        self.open.retain(|open| !gone.contains(&open.view));
    }
}

pub(super) fn reusable(
    pane: &Pane,
    kind: Kind,
    runtime: Option<Runtime>,
    fresh: &Pick,
    settings: &Entity<RhoSettings>,
    cx: &App,
) -> Option<Entity<DraftView>> {
    // An empty draft of the kind on screen is reused, so its settings
    // survive, unless it is in no project and a new session starts
    // elsewhere: in a project, or on another machine; or it continues
    // another lead. One with a message is left for the sidebar,
    // in place of the new one.
    let Pane::Draft(view) = pane else { return None };
    let draft = view.read(cx);
    let replace_scratch = draft.no_project_root(cx) == Some(Root::Scratch)
        && *fresh != Pick::NoProject(draft.cwd().machine.clone());
    let wanted =
        runtime.unwrap_or_else(|| draft::starts_on(kind, fresh.machine(), settings.read(cx), cx));
    let same_runtime = draft.runtime() == wanted;
    (draft.kind() == kind
        && !draft.has_message(cx)
        && !replace_scratch
        && same_runtime
        && !draft.continues())
    .then(|| view.clone())
}
