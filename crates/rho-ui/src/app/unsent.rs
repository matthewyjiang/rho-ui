//! Keeping what the user typed and hasn't sent across runs
//! ([`crate::unsent`]): written [`SAVE_AFTER`] a change and as rho-ui
//! quits, or as its page is hidden or goes, and put back as its draft or session opens again.

use std::time::Duration;

use gpui_kit::{App, Context, Entity, Task, Window};
use rho_ui_core::SessionListing;

use super::{OpenDraft, OpenSession, RhoApp, Standing};
use crate::typed::restart_loses_text;
use crate::{
    draft::SavedDraft,
    machines::{MachineId, MachineWork, SessionKey},
    session_view::SessionView,
    unsent::{DraftId, KeptDraft, Owner, Unsent, Whose},
    updates::Hold,
};

/// How long after a change it is written, with every other change since:
/// what a crash can lose. Measured in a debug build, a write of 2 kB of
/// text takes 14 µs, and up to 2 ms when SQLite checkpoints; an image is
/// written once, 3 ms for 200 kB and 32 ms for 2 MB.
pub(super) const SAVE_AFTER: Duration = Duration::from_secs(1);

/// The messages kept, and the write to come.
#[derive(Default)]
pub(super) struct Saving {
    pub(super) kept: Unsent,
    /// Set from the first change until it is written.
    timer: Option<Task<()>>,
}

/// The draft `open` started from, until the daemon takes its first message.
fn unsaved<'a>(open: &'a OpenSession, cx: &App) -> Option<&'a (DraftId, SavedDraft)> {
    open.draft
        .as_ref()
        .filter(|_| !open.view.read(cx).prompted())
}

impl RhoApp {
    /// Something that may hold an unsent message changed: writes what did,
    /// soon.
    pub(super) fn note_unsent(&mut self, cx: &mut Context<'_, Self>) {
        if self.unsent.timer.is_some() {
            return;
        }
        self.unsent.timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SAVE_AFTER).await;
            let _ = this.update(cx, |this, cx| this.save_unsent(cx));
        }));
    }

    /// Writes each unsent message that changed, and forgets those sent,
    /// cleared or discarded. A discarded draft goes at once: Undo keeps it
    /// again. A new session's first message stays its draft's until the
    /// daemon takes it.
    pub(super) fn save_unsent(&mut self, cx: &App) {
        self.unsent.timer = None;
        let kept = &mut self.unsent.kept;
        let live = |open: &&OpenDraft| open.standing != Standing::Discarded;
        for open in self.drafts.iter().filter(live) {
            let draft = open.view.read(cx);
            match draft.unsent(cx) {
                Some((saved, message)) => {
                    let whose = Whose::Draft {
                        id: open.id.clone(),
                        machine: draft.cwd().machine.clone(),
                        draft: Box::new(saved),
                    };
                    kept.put(whose, message);
                }
                None => kept.remove(&Owner::Draft(open.id.clone())),
            }
        }
        for open in &self.sessions {
            let view = open.view.read(cx);
            // Side chats don't come back.
            if view.is_side() {
                continue;
            }
            let (message, inputs) = (view.unsent(cx), view.unsent_inputs());
            match (message, unsaved(open, cx)) {
                (Some(message), Some((id, draft))) => {
                    let whose = Whose::Draft {
                        id: id.clone(),
                        machine: open.id.machine.clone(),
                        draft: Box::new(draft.clone()),
                    };
                    kept.put(whose, message);
                }
                (None, Some((id, _))) => kept.remove(&Owner::Draft(id.clone())),
                (None, None) if inputs.is_empty() => {
                    kept.remove(&Owner::Session(open.id.clone()));
                }
                (message, None) => {
                    let daemon = view.daemon().info().identity();
                    let whose = Whose::Session {
                        key: open.id.clone(),
                        daemon: daemon.map(|daemon| daemon.id.clone()),
                        inputs,
                    };
                    kept.put(whose, message.unwrap_or_default());
                }
            }
        }
        let (drafts, sessions) = (&self.drafts, &self.sessions);
        kept.retain(|owner| match owner {
            Owner::Draft(id) => {
                let started = |open| unsaved(open, cx).is_some_and(|(from, _)| from == id);
                drafts.iter().filter(live).any(|open| open.id == *id)
                    || sessions.iter().any(started)
            }
            Owner::Session(_) => true,
        });
    }

    /// Brings back the drafts earlier runs left, and has what is unsent
    /// written as rho-ui quits, before its window closes or as that ends
    /// it, and its update wait for what the restart would cut short.
    pub(super) fn keep_unsent(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.unsent.kept = Unsent::load(self.own.clone());
        self.restore_drafts(window, cx);
        let app = cx.weak_entity();
        self.updates.update(cx, |updates, _| {
            let holds = app.clone();
            updates.wait_while(
                move |cx| holds.update(cx, Self::holds_restart).ok().flatten(),
                move |cx| app.upgrade()?.read(cx).work_held(cx),
            );
        });
        cx.on_app_quit(|this, cx| {
            this.save_unsent(cx);
            async {}
        })
        .detach();
        cx.on_release(|this, cx| this.save_unsent(cx)).detach();
    }

    /// Writes all that is typed, in messages and in files.
    pub(super) fn write_typed(&mut self, cx: &mut App) {
        self.save_unsent(cx);
        self.unsaved_files.update(cx, |files, _| files.write());
    }

    /// Writes what changed last to a page's own database, and gives that,
    /// for the tab to keep.
    #[cfg(target_family = "wasm")]
    pub(crate) fn saved_tab(&mut self, cx: &mut App) -> crate::store::StateDb {
        self.write_typed(cx);
        self.own.clone()
    }

    /// Lists the drafts earlier runs left, each asleep until it is shown.
    fn restore_drafts(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let machines = self.machines.read(cx);
        let drafts = (self.unsent.kept).drafts(|machine| machines.get(machine).is_some());
        for kept in drafts {
            self.list_kept(kept, window, cx);
        }
        self.sync_drafts(cx);
    }

    /// Lists the draft `kept`, asleep.
    pub(super) fn list_kept(
        &mut self,
        kept: KeptDraft,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let KeptDraft {
            id,
            machine,
            draft,
            message,
        } = kept;
        let start = draft.start(&machine);
        let view = self.register_draft(draft.kind(), None, start, None, window, cx);
        view.update(cx, |view, cx| {
            view.restore(&machine, draft, message, window, cx);
        });
        if let Some(open) = self.drafts.last_mut() {
            open.id = id;
            open.standing = Standing::Listed;
        }
    }

    /// The first messages `machine`'s daemon hasn't taken, each as the
    /// draft it started from, by its session.
    pub(super) fn untaken_on(&self, machine: &MachineId, cx: &App) -> Vec<(SessionKey, KeptDraft)> {
        let sessions = self.sessions.iter();
        sessions
            .filter(|open| open.id.machine == *machine)
            .filter_map(|open| {
                let (id, draft) = unsaved(open, cx)?;
                let kept = KeptDraft {
                    id: id.clone(),
                    machine: machine.clone(),
                    draft: draft.clone(),
                    message: open.view.read(cx).unsent(cx)?,
                };
                Some((open.id.clone(), kept))
            })
            .collect()
    }

    /// Puts back in `view`, the session `id` opened anew, what was typed and
    /// entered there and not sent.
    pub(super) fn put_back_unsent(
        &mut self,
        id: &SessionKey,
        view: &Entity<SessionView>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if let Some(kept) = self.unsent.kept.session(id) {
            view.update(cx, |view, cx| view.put_back(kept, window, cx));
        }
    }

    /// Forgets what was typed and entered in session `id`, which was deleted.
    pub(super) fn forget_unsent(&mut self, id: &SessionKey) {
        self.unsent.kept.remove(&Owner::Session(id.clone()));
    }

    /// Forgets what was typed on `machine`, as it is gone from the
    /// settings.
    pub(super) fn forget_unsent_on(&mut self, machine: &MachineId, cx: &mut App) {
        self.unsent.kept.forget_machine(machine);
        self.unsaved_files
            .update(cx, |files, cx| files.forget_machine(machine, cx));
    }

    /// Forgets what was typed in the sessions another client deleted: those
    /// `machine`'s daemon doesn't list, once it says it has none of them.
    pub(super) fn listed_for_unsent(
        &mut self,
        machine: &MachineId,
        listing: &SessionListing,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(daemon) = self.daemon(machine).cloned() else {
            return;
        };
        let Some(identity) = daemon.info().identity() else {
            return;
        };
        let unlisted = self.unsent.kept.unlisted(machine, &identity.id, listing);
        if unlisted.is_empty() {
            return;
        }
        cx.spawn(async move |this, cx| {
            for key in unlisted {
                if !matches!(daemon.has_session(&key.id).await, Ok(false)) {
                    continue;
                }
                let _ = this.update(cx, |this, _| {
                    if this.opened(&key).is_none() {
                        this.forget_unsent(&key);
                    }
                });
            }
        })
        .detach();
    }

    /// The work here that a restart of rho-ui would cut short, whether a
    /// page or the desktop app.
    pub(super) fn work_held(&self, cx: &App) -> Option<Hold> {
        let sessions = self.sessions.iter();
        sessions
            .filter_map(|open| open.view.read(cx).holds_restart(cx))
            .chain(
                (self.drafts.iter())
                    .any(|open| open.view.read(cx).sending())
                    .then_some(Hold::Message),
            )
            .chain(restart_loses_text(cx).then_some(Hold::Text))
            .chain(MachineWork::is_under_way(cx).then_some(Hold::Machine))
            .chain((self.installs.read(cx).any_changing()).then_some(Hold::Rho))
            .min()
    }
}
