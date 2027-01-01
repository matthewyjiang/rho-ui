use super::{
    draft, session_list, App, Context, DraftRow, DraftView, Entity, EntityId, Kind, LaunchDir,
    MachineId, Pane, Pick, Place, RhoApp, Root, Runtime, SessionKey, Standing, Window,
};

impl RhoApp {
    /// The project of the session or draft on screen, else where the last
    /// new session started. A session or draft in no project, a lead's, a
    /// scratch one or a bot's, counts as none.
    fn current_project(&self, cx: &App) -> Option<Place> {
        let on_screen = match &self.pane {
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
    pub(super) fn new_session_start(&self, cx: &App) -> Pick {
        if let Some(place) = self.current_project(cx) {
            return Pick::Folder(place);
        }
        let local = MachineId::local();
        if self.projects.read(cx).roots().next().is_none() {
            return Pick::NoProject(local);
        }
        let dir = match &self.launch.dir {
            LaunchDir::Given(dir) => Some(dir.clone()),
            LaunchDir::Default(dir) => dir.clone(),
        };
        match dir.or_else(|| self.workspaces.read(cx).home(&local)) {
            Some(dir) => Pick::Folder(Place::new(local, dir)),
            None => Pick::NoProject(local),
        }
    }

    /// Where a new session would start in no project
    /// ([`Self::new_session_start`]), `rho-ui DIR` makes DIR the first
    /// project instead, for New session to start in.
    pub(super) fn first_project(&mut self, cx: &mut App) -> Option<Place> {
        let LaunchDir::Given(dir) = &self.launch.dir else {
            return None;
        };
        if !matches!(self.new_session_start(cx), Pick::NoProject(_)) {
            return None;
        }
        let root = Place::new(MachineId::local(), dir.clone());
        self.projects.update(cx, |projects, cx| {
            if projects.add(root.clone()) {
                cx.notify();
            }
        });
        Some(root)
    }

    /// Shows a draft of `kind` and opens its session right away, on
    /// `runtime`, or what the machine starts sessions on, in `start` if given, else where a new session starts
    /// ([`Self::new_session_start`]): a lead's on that machine. An empty
    /// draft reused moves to `start`.
    pub(super) fn new_draft(
        &mut self,
        kind: Kind,
        runtime: Option<Runtime>,
        start: Option<Place>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        // A clone or a folder made since the last New session is a project
        // now, for a session to start in or a lead to work in.
        for connection in &self.connections {
            self.find_projects(&connection.machine, cx);
        }
        let fresh = start
            .clone()
            .map_or_else(|| self.new_session_start(cx), Pick::Folder);
        // An empty draft of the kind on screen is reused, so its settings
        // survive, unless it is in no project and a new session starts
        // elsewhere: in a project, or on another machine; or it continues
        // another lead. One with a message is left for the sidebar,
        // in place of the new one.
        if let Pane::Draft(view) = &self.pane {
            let draft = view.read(cx);
            let replace_scratch = draft.no_project_root(cx) == Some(Root::Scratch)
                && fresh != Pick::NoProject(draft.cwd().machine.clone());
            let wanted = runtime.unwrap_or_else(|| {
                draft::starts_on(kind, fresh.machine(), self.rho_settings.read(cx), cx)
            });
            let same_runtime = draft.runtime() == wanted;
            if draft.kind() == kind
                && !draft.has_message(cx)
                && !replace_scratch
                && same_runtime
                && !draft.continues()
            {
                let view = view.clone();
                if let Some(start) = start {
                    view.update(cx, |draft, cx| draft.move_to_project(start, window, cx));
                }
                self.show(Pane::Draft(view), window, cx);
                return;
            }
        }
        self.make_draft(kind, runtime, fresh, window, cx);
    }

    /// Shows the draft `id` the sidebar lists.
    pub(super) fn open_draft(
        &mut self,
        id: EntityId,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let view = self
            .drafts
            .iter()
            .find(|open| open.view.entity_id() == id)
            .map(|open| open.view.clone());
        if let Some(view) = view {
            self.show(Pane::Draft(view), window, cx);
        }
    }

    /// The user left `draft`. With a message, it stays, listed in the
    /// sidebar as the one left last; without, it goes, and with it its
    /// session.
    pub(super) fn leave_draft(&mut self, draft: &Entity<DraftView>, cx: &App) {
        let Some(ix) = self.drafts.iter().position(|open| open.view == *draft) else {
            return;
        };
        if self.drafts[ix].standing == Standing::Discarded {
            return;
        }
        let mut open = self.drafts.remove(ix);
        if draft.read(cx).has_message(cx) {
            open.standing = Standing::Listed;
            self.drafts.push(open);
        }
    }

    /// Lists the drafts left with a message in the sidebar, the one left
    /// last on top.
    pub(super) fn sync_drafts(&mut self, cx: &mut Context<'_, Self>) {
        self.note_unsent(cx);
        let shown = match &self.pane {
            Pane::Draft(view) => Some(view.entity_id()),
            Pane::Empty | Pane::Session(_) => None,
        };
        let rows = self
            .drafts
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
            .collect();
        self.sidebar
            .update(cx, |sidebar, cx| sidebar.set_drafts(rows, shown, cx));
    }

    /// `machine`'s drafts.
    pub(super) fn drafts_on(&self, machine: &MachineId, cx: &App) -> Vec<Entity<DraftView>> {
        self.drafts
            .iter()
            .filter(|open| open.view.read(cx).cwd().machine == *machine)
            .map(|open| open.view.clone())
            .collect()
    }

    /// The draft whose session is `id`.
    pub(super) fn draft_with(&self, id: &SessionKey, cx: &App) -> Option<Entity<DraftView>> {
        self.drafts
            .iter()
            .find(|open| open.view.read(cx).session_key().as_ref() == Some(id))
            .map(|open| open.view.clone())
    }
}
