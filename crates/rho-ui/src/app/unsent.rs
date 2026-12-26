//! Keeping what the user typed and hasn't sent across runs
//! ([`crate::unsent`]): written [`SAVE_AFTER`] a change and as rho-ui
//! quits, or as its page is hidden or goes, and put back as its draft or session opens again.

use std::time::Duration;

use gpui_kit::{App, Context, Entity, SharedString, Task, Window};
use rho_ui_core::{
    session_list::{NEW_SESSION, UNTITLED},
    DaemonId, SessionListing,
};

use super::{OpenDraft, OpenSession, RhoApp, Standing};
use crate::typed::restart_loses_text;
use crate::{
    draft::{DraftView, SavedDraft},
    machines::{KnownDaemons, MachineId, MachineWork, Place, RemoteMachine, SessionKey},
    session_view::SessionView,
    settings::Settings,
    unsaved_files::{FileKey, Unsaved},
    unsent::{DraftId, KeptDraft, Message, Owner, Unsent, Whose},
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
    /// What waits for machines to be back, only until rho-ui ends.
    left: Vec<Left>,
}

/// What was typed on a machine that left the settings though nobody removed
/// it here, and its projects.
struct Left {
    machine: MachineId,
    rho: Rho,
    messages: Vec<(Whose, Message)>,
    files: Vec<(FileKey, Unsaved)>,
    projects: Vec<Place>,
}

/// The Rho a machine runs, told from another under the same ID.
struct Rho {
    /// `None` before rho 3.16, which names none.
    daemon: Option<DaemonId>,
    address: String,
}

impl Rho {
    /// Whether `other` is this one: its daemon is, or where one of them names
    /// none, it is at the same address.
    fn is(&self, other: &Self) -> bool {
        match (&self.daemon, &other.daemon) {
            (Some(one), Some(other)) => one == other,
            _ => self.address == other.address,
        }
    }
}

/// The draft `open` started from, until the daemon takes its first message.
fn unsaved<'a>(open: &'a OpenSession, cx: &App) -> Option<&'a (DraftId, SavedDraft)> {
    open.draft
        .as_ref()
        .filter(|_| !open.view.read(cx).prompted())
}

/// The first three of `names`, each cut to a length that a notice has room
/// for, and how many more there are.
fn some_of(names: &[SharedString]) -> String {
    const SHOWN: usize = 3;
    const LONGEST: usize = 40;
    let cut = |name: &SharedString| match name.char_indices().nth(LONGEST) {
        Some((at, _)) => format!("{}…", name[..at].trim_end()),
        None => name.to_string(),
    };
    let shown = names.iter().take(SHOWN).map(cut).collect::<Vec<_>>();
    match names.len().saturating_sub(SHOWN) {
        0 => shown.join(", "),
        more => format!("{} and {more} more", shown.join(", ")),
    }
}

/// Says that the messages and surface inputs `unsent`, and the files
/// `unsaved`, wait for the machine that would be added as `name`, if there are
/// any, and that they do `until` then.
fn what_waits(
    unsent: &[SharedString],
    unsaved: &[SharedString],
    name: &str,
    until: &str,
) -> Option<String> {
    let waits: Vec<String> = [("Not sent", unsent), ("Not saved", unsaved)]
        .into_iter()
        .filter(|(_, names)| !names.is_empty())
        .map(|(what, names)| format!("{what}: {}.\n", some_of(names)))
        .collect();
    (!waits.is_empty()).then(|| {
        let waits = waits.concat();
        format!("{waits}To get this back, add the same machine again as {name} before {until}.")
    })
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

    /// Forgets the message of `draft`, which moved to another.
    pub(super) fn forget_unsent_draft(&mut self, draft: &Entity<DraftView>) {
        if let Some(open) = self.drafts.iter().find(|open| open.view == *draft) {
            self.unsent.kept.remove(&Owner::Draft(open.id.clone()));
        }
    }

    /// Sets aside what was typed on `machine`, which left the settings though
    /// nobody removed it here, and its `projects`, until it is back or rho-ui
    /// ends. Says so, and names what waits.
    pub(super) fn set_unsent_aside(
        &mut self,
        machine: &RemoteMachine,
        projects: Vec<Place>,
        cx: &mut Context<'_, Self>,
    ) {
        let (id, label) = (&machine.id, machine.shown_label());
        let messages = self.unsent.kept.take_machine(id);
        let files = self.unsaved_files.clone();
        let files = files.update(cx, |files, cx| files.take_machine(id, cx));
        let sidebar = self.sidebar.read(cx);
        let unsent: Vec<SharedString> = messages
            .iter()
            .map(|(whose, message)| match whose {
                Whose::Session { key, .. } => sidebar
                    .session_title(key)
                    .unwrap_or_else(|| UNTITLED.into()),
                Whose::Draft { .. } => {
                    let mut lines = message.text.lines().map(str::trim);
                    let line = lines.find(|line| !line.is_empty());
                    line.map_or_else(|| NEW_SESSION.into(), |line| line.to_owned().into())
                }
            })
            .collect();
        let unsaved: Vec<SharedString> = files
            .iter()
            .map(|(key, _)| {
                let name = key.path.rsplit(['/', '\\']).next();
                name.unwrap_or(&key.path).to_owned().into()
            })
            .collect();
        // Added again, it gets its ID from its name.
        let named = MachineId::new_remote(&label, |_| false) == *id;
        let name = if named { &label } else { id.as_str() };
        let until = if self.machines.read(cx).in_page() {
            "you close or reload this page"
        } else {
            "Rho UI closes"
        };
        let text = what_waits(&unsent, &unsaved, name, until).map(Into::into);
        crate::failure::note_app(format!("{label} was removed elsewhere"), text, cx);
        self.unsent.left.push(Left {
            machine: id.clone(),
            rho: Rho {
                daemon: KnownDaemons::of(id, cx),
                address: machine.reach.address().to_owned(),
            },
            messages,
            files,
            projects,
        });
    }

    /// Forgets what waits for the Rho of `machine`, which the user removed
    /// here. Another's that had its ID still waits.
    pub(super) fn forget_aside(&mut self, machine: &RemoteMachine, cx: &App) {
        let rho = Rho {
            daemon: KnownDaemons::of(&machine.id, cx),
            address: machine.reach.address().to_owned(),
        };
        let left = &mut self.unsent.left;
        left.retain(|left| left.machine != machine.id || !left.rho.is(&rho));
    }

    /// `machine` is connected, to a daemon that calls itself `daemon`. What
    /// was set aside for that very Rho is there again; another's still waits,
    /// as it never shows on a machine that only has the same name.
    pub(super) fn bring_unsent_back(
        &mut self,
        machine: &MachineId,
        daemon: Option<&DaemonId>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(reached) = cx.global::<Settings>().machine(machine.as_str()) else {
            return;
        };
        let now = Rho {
            daemon: daemon.cloned(),
            address: reached.reach.address().to_owned(),
        };
        let is_back = |left: &mut Left| left.machine == *machine && left.rho.is(&now);
        let back: Vec<Left> = self.unsent.left.extract_if(.., is_back).collect();
        for mut left in back {
            self.projects.update(cx, |projects, cx| {
                for project in left.projects.drain(..) {
                    projects.add(project);
                }
                cx.notify();
            });
            let files = std::mem::take(&mut left.files);
            self.unsaved_files
                .update(cx, |unsaved, cx| unsaved.put_back(files, cx));
            for (whose, message) in std::mem::take(&mut left.messages) {
                let Some(message) = self.unsent.kept.put_back(&whose, &message) else {
                    left.messages.push((whose, message));
                    continue;
                };
                if let Whose::Draft { id, machine, draft } = whose {
                    let draft = *draft;
                    let kept = KeptDraft {
                        id,
                        machine,
                        draft,
                        message,
                    };
                    self.list_kept(kept, window, cx);
                }
            }
            // What the database didn't take is tried again.
            if !left.messages.is_empty() {
                self.unsent.left.push(left);
            }
            self.sync_drafts(cx);
        }
    }

    /// Whether a restart or a reload would lose text now, or the projects of
    /// a machine that may be back.
    pub(crate) fn loses_text(&self, cx: &App) -> bool {
        let mut left = self.unsent.left.iter();
        left.any(|left| {
            !left.messages.is_empty() || !left.files.is_empty() || !left.projects.is_empty()
        }) || restart_loses_text(cx)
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
            .chain(self.loses_text(cx).then_some(Hold::Text))
            .chain(MachineWork::is_under_way(cx).then_some(Hold::Machine))
            .chain((self.installs.read(cx).any_changing()).then_some(Hold::Rho))
            .min()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(names: &[&str]) -> Vec<SharedString> {
        let names = names.iter();
        names.map(|name| (*name).to_owned().into()).collect()
    }

    #[test]
    fn a_notice_says_what_waits_only_if_something_does() {
        let (unsent, unsaved) = (names(&["Fix login"]), names(&["main.rs"]));
        let says = |unsent, unsaved| what_waits(unsent, unsaved, "devbox", "Rho UI closes");
        assert_eq!(says(&[], &[]), None);
        assert_eq!(
            says(&unsent, &unsaved).as_deref(),
            Some(
                "Not sent: Fix login.\nNot saved: main.rs.\n\
                 To get this back, add the same machine again as devbox before Rho UI closes."
            )
        );
    }

    #[test]
    fn work_waits_for_the_same_rho() {
        let rho = |daemon: Option<&str>, address: &str| Rho {
            daemon: daemon.map(|id| DaemonId::new(id).expect("an id")),
            address: address.to_owned(),
        };
        let one = "00000000-0000-4000-8000-000000000001";
        let two = "00000000-0000-4000-8000-000000000002";
        let left = rho(Some(one), "a:1");
        assert!(left.is(&rho(Some(one), "b:1")), "moved");
        assert!(!left.is(&rho(Some(two), "a:1")), "another at its address");
        assert!(left.is(&rho(None, "a:1")), "one of them names none");
        assert!(!left.is(&rho(None, "b:1")), "maybe another");
    }

    #[test]
    fn a_notice_names_three_and_counts_the_rest() {
        assert_eq!(some_of(&names(&["a", "b", "c"])), "a, b, c");
        assert_eq!(
            some_of(&names(&["a", "b", "c", "d", "e"])),
            "a, b, c and 2 more"
        );
        let long = "é".repeat(41);
        assert_eq!(some_of(&names(&[&long])), format!("{}…", "é".repeat(40)));
    }
}
