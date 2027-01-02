//! The [`Client`]: every machine the app connects to, their sessions, and
//! one stream of what changes ([`Client::next_event`]).
//!
//! Its background work, each machine's connection (`link.rs`) and job
//! list, runs on a runtime of its own, one worker thread, so the app needs
//! no Rust executor: every method is a plain future that any executor can
//! poll, Swift's included, or a plain function.

pub(crate) mod conversation;
mod events;
pub(crate) mod icons;
pub(crate) mod reactions;
pub(crate) mod settings;
pub(crate) mod terminal;
pub(crate) mod upload;

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque},
    fmt,
    future::Future,
    path::PathBuf,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex, MutexGuard, OnceLock, Weak,
    },
    time::Duration,
};

use rho_ui_core::{
    folders::{FolderMaker, PathStyle, Root},
    session_list::Activity,
    Answer, BridgeAddress, BridgeTarget, Capability, Continuity, Cursor, Daemon, DaemonError,
    DaemonEvent, DaemonId, DaemonTarget, Delay, Detached, During, Form, Kind, NewSessionMark,
    RunState, Session, SessionId, SessionKey, SurfaceActionError, TurnInstant,
};
use tokio::{
    sync::{mpsc, oneshot, watch, Mutex as AsyncMutex, Notify},
    task::JoinHandle,
};

use crate::{
    bot::{Bots, MachineBotEntry},
    event::{ClientError, ClientEvent, ConnectionState, DetachReason, ListState, Resume},
    handoff::Listed,
    image::{self, ImageError, ImageRef},
    join::{self, Joins},
    link::{self, Command},
    lock,
    outgoing::{prompt_for, OutgoingAttachment},
    session_list::{
        self, session_key, AgentsListing, ListToggle, Live, Read, SessionListing, SessionMove,
        Sessions,
    },
    snapshot::InputPrompt,
    surface::{Drafts, Surface, SurfaceEdit, SurfaceTarget, Surfaces},
    timeline::{Composing, ContextUse, SessionTimeline, SessionWriter, TurnState},
    transcript::Transcript,
};

/// A machine to connect to: its daemon's WebSocket bridge, and the token
/// the app keeps for it. `Debug` leaves the token out, and Swift describes
/// one by it (`"\(machine)"`); only reflection, as `dump`, shows the token.
#[derive(Clone, PartialEq, Eq, uniffi::Record)]
#[uniffi::export(Debug)]
pub struct Machine {
    /// The app's own name for it, unique within the client: events and
    /// rows name the machine by it.
    pub id: String,
    /// The bridge's address, such as `wss://devbox.tailnet.ts.net/ws`.
    pub address: String,
    /// The bridge's token, `rho_daemon_` and 64 hex digits.
    pub token: String,
}

impl fmt::Debug for Machine {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Machine")
            .field("id", &self.id)
            .field("address", &self.address)
            .finish_non_exhaustive()
    }
}

/// One prompt's name, which makes sending it again safe: the daemon starts
/// no second turn for a prompt whose key is that of the session's latest
/// turn. Make one per prompt, and send it with every try of that prompt,
/// as after a connection that closed before the daemon answered. An object
/// rather than a record: rho-ui-core's key is opaque, and the app only
/// holds it.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Object, serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
pub struct PromptKey(rho_ui_core::PromptKey, #[serde(skip)] Arc<OnceLock<bool>>);

#[uniffi::export]
impl PromptKey {
    /// A key no other prompt has.
    #[uniffi::constructor]
    pub fn new() -> Self {
        Self(rho_ui_core::PromptKey::generate(), Arc::default())
    }
}

impl Default for PromptKey {
    fn default() -> Self {
        Self::new()
    }
}

/// Whether the app is in front, where the person sees what it shows
/// ([`Client::set_focus`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum Focus {
    /// In front, where the person sees it.
    Focused,
    /// Behind something, as the app switcher, or in the background.
    Unfocused,
}

/// An answer to an [`InputPrompt`]. `Debug` leaves a secret out, and Swift
/// describes one by it; only reflection, as `dump`, shows the secret.
#[derive(Clone, PartialEq, Eq, uniffi::Enum)]
#[uniffi::export(Debug)]
pub enum InputReply {
    /// One of an [`crate::InputForm::Choices`]' options, by its ID, with
    /// the text typed in its box, which a denial gives as its reason and a
    /// plan approval as its feedback.
    Choice {
        /// The option's [`crate::InputOption::id`].
        id: String,
        /// The text typed, or empty.
        text: String,
    },
    /// An [`crate::InputForm::Questions`]' answers: the values each
    /// question's answer sends, by question ID.
    Questions {
        /// The answers.
        answers: HashMap<String, Vec<String>>,
    },
    /// An [`crate::InputForm::Secret`]'s value.
    Secret {
        /// The secret.
        value: String,
    },
    /// Turns down a questionnaire or a secret.
    Decline,
}

impl fmt::Debug for InputReply {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Choice { id, .. } => f
                .debug_struct("Choice")
                .field("id", id)
                .finish_non_exhaustive(),
            Self::Questions { answers } => f
                .debug_struct("Questions")
                .field("answers", answers)
                .finish(),
            Self::Secret { .. } => f.write_str("Secret([redacted])"),
            Self::Decline => f.write_str("Decline"),
        }
    }
}

/// Every machine the app connects to, and what their sessions do.
#[derive(uniffi::Object)]
pub struct Client {
    pub(crate) inner: Arc<Inner>,
    events: AsyncMutex<mpsc::UnboundedReceiver<Delivery>>,
    /// Shut down without waiting when the client goes.
    runtime: Option<tokio::runtime::Runtime>,
}

impl fmt::Debug for Client {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Client")
            .field(
                "machines",
                &lock(&self.inner.machines)
                    .entries
                    .keys()
                    .collect::<Vec<_>>(),
            )
            .finish_non_exhaustive()
    }
}

// The app holds the client from any thread, and across awaits.
const _: () = {
    const fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<Client>();
    assert_send_sync::<ClientEvent>();
    assert_send_sync::<Machine>();
    assert_send_sync::<PromptKey>();
    assert_send_sync::<InputReply>();
    assert_send_sync::<WriteLease>();
};

impl Client {
    /// Whether what `session` showed last can still be read: it is followed,
    /// or was left lately.
    #[must_use]
    pub fn remembers(&self, machine: &str, session: &str) -> bool {
        self.inner
            .machine(machine)
            .is_ok_and(|link| link.state().read(session).is_some())
    }

    /// The bytes of `image` when an entry of the session holds it, at once:
    /// what [`Self::image`] gives for one, for the app to know its size
    /// before it shows. `None` for one that has to be read first.
    #[must_use]
    pub fn held_image(
        &self,
        machine: &str,
        session: &str,
        image: &ImageRef,
    ) -> Option<Result<Vec<u8>, ImageError>> {
        match *image {
            ImageRef::Held {
                entry,
                index,
                bytes,
                hash,
            } => Some(self.held(machine, session, entry, index, (bytes, hash))),
            _ => None,
        }
    }

    fn held(
        &self,
        machine: &str,
        session: &str,
        entry: u32,
        index: u32,
        content: (u64, u64),
    ) -> Result<Vec<u8>, ImageError> {
        let link = self.inner.machine(machine)?;
        let state = link.state();
        let (transcript, session) =
            state
                .read(session)
                .ok_or_else(|| ClientError::NotAttached {
                    session: session.to_owned(),
                })?;
        image::held(
            transcript.entries(session),
            transcript.entry_index(entry).unwrap_or(u32::MAX),
            index,
            content,
        )
    }
}

#[uniffi::export]
impl Client {
    /// A client connected to nothing yet.
    ///
    /// # Panics
    ///
    /// If the OS refuses this process a thread.
    #[uniffi::constructor]
    pub fn new() -> Self {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .thread_name("rho-mobile-client")
            .enable_time()
            .build()
            .expect("the OS lets this process start a thread");
        let (sender, events) = mpsc::unbounded_channel();
        let inner = Arc::new(Inner {
            handle: runtime.handle().clone(),
            next_pairing: AtomicU64::new(1),
            machines: Mutex::new(Machines {
                events: Events(sender),
                entries: BTreeMap::new(),
                retiring: Vec::new(),
                sessions: Sessions::default(),
                bots: Bots::default(),
                joins: Joins::default(),
                known_daemons: BTreeMap::new(),
                focus: Focus::Focused,
            }),
            timing: Mutex::new(link::Timing::default()),
            join_poll: Mutex::new(join::DEFAULT_POLL_INTERVAL),
        });
        runtime.spawn(tick(Arc::downgrade(&inner)));
        Self {
            inner,
            events: AsyncMutex::new(events),
            runtime: Some(runtime),
        }
    }

    /// Connects to `machine`, and keeps it connected: it is dialed again
    /// whenever its connection drops, until [`Self::remove`]. A machine
    /// already of that ID is replaced, and [`ClientEvent::MachineRemoved`]
    /// ends that ID's queued events before the replacement's. Its
    /// connection's state, and then its sessions, come as events.
    ///
    /// # Errors
    ///
    /// [`ClientError::InvalidAddress`] or [`ClientError::InvalidToken`];
    /// nothing is dialed then.
    pub fn connect(&self, machine: &Machine) -> Result<(), ClientError> {
        self.connect_machine(machine, PushOwnership::default())
    }

    /// Restores push state for this exact bridge token. Only a one-time
    /// redemption owns an interrupted registration before its reply.
    ///
    /// # Errors
    ///
    /// As [`Self::connect`].
    pub fn connect_with_push(
        &self,
        machine: &Machine,
        ownership: PushOwnership,
    ) -> Result<(), ClientError> {
        self.connect_machine(machine, ownership)
    }

    /// Which pairing of machine `id` is connected now: a fresh number each
    /// time the app connects one, so a write or event meant for a machine
    /// removed or replaced meanwhile can never act on its replacement.
    pub fn machine_pairing(&self, id: &str) -> Option<u64> {
        lock(&self.inner.machines)
            .entries
            .get(id)
            .map(|entry| entry.link.pairing)
    }

    /// Disconnects machine `id` and forgets it, with its sessions.
    pub fn remove(&self, id: &str) {
        // Bound first, so the machines lock is released before retiring.
        let removed = {
            let mut machines = lock(&self.inner.machines);
            machines.known_daemons.remove(id);
            let removed = machines.remove(id);
            machines.events.send(ClientEvent::MachineRemoved {
                machine: id.to_owned(),
            });
            removed
        };
        if let Some(link) = removed {
            link.retire();
        }
    }

    /// Disconnects pairing `pairing` of machine `id` and forgets it at
    /// once, with its sessions, while unregistering its push registration
    /// on that pairing's own connection in the background. The unregister
    /// is bounded best-effort: the wait for a push write already under way
    /// and the unregister together get the connection transport budget, so
    /// a stalled answer can't keep the old link open, and it always closes.
    /// A machine re-paired under the same ID is another pairing the late
    /// write can't touch. Returns whether that pairing was connected.
    pub fn remove_unregistering_push(&self, machine: &str, pairing: u64) -> bool {
        // Bound first, so the machines lock is released before retiring.
        let removed = {
            let mut machines = lock(&self.inner.machines);
            if machines
                .entries
                .get(machine)
                .is_none_or(|entry| entry.link.pairing != pairing)
            {
                return false;
            }
            let removed = machines
                .remove(machine)
                .map(|link| machines.retire_push(link));
            // Same fence as [`Self::remove`]: the app ignores this ID's queued
            // events until it sees the removal, including a replacement pairing.
            machines.events.send(ClientEvent::MachineRemoved {
                machine: machine.to_owned(),
            });
            removed
        };
        if let Some((link, done)) = removed {
            link.retire_unregistering_push(&self.inner, done);
        }
        true
    }

    /// The next change, in the order they happened. One loop in the app
    /// awaits it.
    pub async fn next_event(&self) -> ClientEvent {
        let mut events = self.events.lock().await;
        while let Some(delivery) = events.recv().await {
            match delivery {
                Delivery::Event(event) => return event,
                Delivery::Drained(done) => {
                    let _ = done.send(());
                }
            }
        }
        // The client holds the sender, so this never ends.
        std::future::pending().await
    }

    /// The session list as it stands, every machine's.
    pub fn sessions(&self) -> SessionListing {
        lock(&self.inner.machines).sessions.listing().clone()
    }

    /// Session `session` of `machine`'s agents, as rho-ui's desktop lists
    /// them in its Agents tab: a lead's whole tree, workers and all, or
    /// another session's children. `None` for a session the desktop offers
    /// no Agents tab for: no lead, and it started nothing. Read them as you
    /// attach the session ([`Self::attach`]); from then until
    /// [`Self::detach`], a change comes as [`ClientEvent::SessionsChanged`],
    /// though the list may show none: ask again on each.
    pub fn agents(&self, machine: &str, session: &str) -> Option<AgentsListing> {
        lock(&self.inner.machines).sessions.agents(machine, session)
    }

    /// Opens, folds or pages what `toggle` names in the session list, which
    /// comes again as [`ClientEvent::SessionsChanged`]. The folds last as
    /// long as the client.
    pub fn toggle(&self, toggle: &ListToggle) {
        self.inner.change_list(|sessions| sessions.toggle(toggle));
    }

    /// Keeps the session list to the sessions whose title, or a project
    /// they work in, holds `query`; empty searches for nothing.
    pub fn search(&self, query: &str) {
        self.inner.change_list(|sessions| sessions.search(query));
    }

    /// Keeps the session list to machine `machine`'s sessions, or with
    /// `None`, lists every machine's. The app owns the choice: it lasts
    /// until the app makes another, the machine's removal included.
    pub fn filter(&self, machine: Option<String>) {
        self.inner.change_list(|sessions| sessions.keep_to(machine));
    }

    /// Moves session `session` of `machine` as `to` says, one of its row's
    /// [`crate::ListRow::moves`], and its family with it: the list shows
    /// the move at once, and each session's daemon keeps its mark, so every
    /// client shows the same: a family may run on several machines. Once a
    /// daemon took its marks, or refused one, its sessions are listed
    /// again, which replaces what the list showed with what it saved. A
    /// second move right after may show undone for a moment, until the
    /// listing after it lands.
    ///
    /// # Errors
    ///
    /// If the machine, or another its family runs on, has no current list,
    /// or a daemon refuses, as one from before session marks does: the list
    /// shows the sessions as their daemons have them, those of a machine
    /// not connected as they were.
    pub async fn move_session(
        &self,
        machine: &str,
        session: &str,
        to: SessionMove,
    ) -> Result<(), ClientError> {
        self.move_with_undo(machine, session, to, None)
            .await
            .map(|_| ())
    }

    /// Puts session `session` of `machine` on screen, in place of any
    /// other: the person sees it, so its Done clears, here and in its
    /// daemon, which keeps Done for every client, as rho-ui's desktop does
    /// for the session it shows. While the app is in front
    /// ([`Self::set_focus`]), a turn that ends on screen leaves it not
    /// Done. One whose machine isn't connected stays Done until it is.
    pub fn on_screen(&self, machine: &str, session: &str) {
        let mut machines = lock(&self.inner.machines);
        machines.sessions.show(Some(&session_key(machine, session)));
        // Opening a session is seeing it, in front or not.
        let seen = machines.see_on_screen();
        self.inner.emit_seen(machines, seen);
    }

    /// Puts no session on screen, as on the session list.
    pub fn off_screen(&self) {
        self.inner.change_list(|sessions| sessions.show(None));
    }

    /// Says whether the app is in front, where the person sees the session
    /// on screen ([`Self::on_screen`]), as rho-ui's desktop takes its
    /// window's focus: a turn that ends on screen while the app isn't in
    /// front, as in the app switcher, shows Done until it is again. It is
    /// in front from the start.
    pub fn set_focus(&self, focus: Focus) {
        let mut machines = lock(&self.inner.machines);
        if machines.focus == focus {
            return;
        }
        machines.focus = focus;
        let seen = machines.see_in_focus();
        self.inner.emit_seen(machines, seen);
    }

    /// Dials every machine whose connection closed or failed, as the app
    /// does when it comes to the foreground: each connection that gets
    /// through attaches the open sessions again from their cursors, then
    /// reads the session list afresh. One a suspend had yet to close stays
    /// up, its sends going on.
    pub fn resume_now(&self) {
        for machine in self.inner.machines() {
            machine.resume_now();
        }
    }

    /// Counts one logical write of `machine` as on its way until the lease
    /// drops. A start holds one across its open, attach and first prompt,
    /// so a suspend doesn't close the connection between them.
    ///
    /// # Errors
    ///
    /// If the machine is gone, or a suspend already ordered its connection
    /// closed.
    pub fn hold_write(&self, machine: &str) -> Result<WriteLease, ClientError> {
        let link = self.inner.machine(machine)?;
        let (_daemon, write) = link.daemon_for_write(machine)?;
        Ok(write)
    }

    /// Marks every machine as suspending, synchronously, as the app does on
    /// its way to the background. Call it before [`Self::suspend`]: the
    /// suspend future may first run after the app has come back, and this
    /// ordering is what keeps such a resume from being overwritten. Writes
    /// already due may finish until the close is ordered.
    pub fn begin_suspend(&self) {
        for machine in self.inner.machines() {
            machine.begin_suspend();
        }
    }

    /// Waits for what is on its way to a daemon to be acked, then closes
    /// every connection, as the app does when it goes to the background,
    /// and dials nothing until [`Self::resume_now`]. Returns once they are
    /// closed. A resume before the sends are acked keeps the connections up.
    ///
    /// [`Self::begin_suspend`] starts the hold synchronously; without it this
    /// only observes a hold already begun.
    pub async fn suspend(&self) {
        let machines = self.inner.machines();
        futures::future::join_all(machines.iter().map(MachineLink::suspend)).await;
    }

    /// Closes every connection now, rather than waiting for what is on its
    /// way, as when iOS ends the app's background time. What a cut send was
    /// carrying goes again after [`Self::resume_now`], as after any other
    /// cut.
    pub fn suspend_now(&self) {
        for machine in self.inner.machines() {
            machine.suspend_now();
        }
    }

    /// Follows session `session` of `machine`: its timeline comes as
    /// [`ClientEvent::TimelineReplaced`] once the daemon has replayed it,
    /// then changes as [`ClientEvent::TimelineChanged`] and the like. It stays
    /// followed across reconnects until [`Self::detach`]. While the machine
    /// is offline the session is remembered, and attaches when it connects.
    ///
    /// A subagent's session, as the session list last read it, is observed
    /// instead, as rho-ui's desktop opens one (`app.rs` `open_subagent`):
    /// a session its run writes can't be attached to, and watching holds
    /// nothing, so its parent can still follow it up. Once its run ended,
    /// what it showed is all there is, until the person's first prompt to
    /// it attaches it ([`Self::prompt`]). Following it again reads it
    /// afresh.
    ///
    /// # Errors
    ///
    /// If the machine is gone, or the daemon refuses an attach it answers:
    /// the session isn't followed then. One the connection cuts off stays
    /// followed, and goes again on the next connection.
    pub async fn attach(&self, machine: &str, session: &str) -> Result<(), ClientError> {
        let link = self.inner.machine(machine)?;
        let (daemon, how) = {
            // Held across the follow, so no read of the list falls between
            // what it says of the session and the session's opening.
            let mut machines = lock(&self.inner.machines);
            let (role, how) = if machines.sessions.is_subagent(machine, session) {
                (Role::Subagent, Follow::Observe)
            } else {
                (Role::Own, Follow::Attach)
            };
            let daemon = link.state().follow(machine, session, role)?;
            link.read_continues(&machines.sessions, session);
            let seat = machines.chat_seat(machine, session);
            if let Some(open) = link.state().sessions.get_mut(session) {
                open.transcript.set_chat(seat);
            }
            link.touch();
            // A change since the app read its agents, before this follow,
            // comes now.
            machines.emit_list();
            (daemon, how)
        };
        let Some((daemon, attachment, cursor)) = daemon else {
            return Ok(());
        };
        match link
            .attach(&self.inner, &daemon, attachment, session, cursor, how)
            .await
        {
            Ok(()) | Err(ClientError::Closed) => Ok(()),
            Err(error) => {
                if link.close(&self.inner, session, None, Some(attachment)) {
                    Err(error)
                } else {
                    Ok(())
                }
            }
        }
    }

    /// Stops following `session`. The session, and any turn it runs, stay
    /// in the daemon.
    ///
    /// # Errors
    ///
    /// If the daemon refuses; the session is forgotten here anyway.
    pub async fn detach(&self, machine: &str, session: &str) -> Result<(), ClientError> {
        let link = self.inner.machine(machine)?;
        link.close(&self.inner, session, None, None);
        let Ok(daemon) = link.daemon(machine) else {
            return Ok(());
        };
        // Sent even when the session was already forgotten here: an attach
        // of it may still be on its way, which this then follows on the wire.
        daemon.detach(&SessionId::from(session)).await?;
        Ok(())
    }

    /// Stops following like [`Self::detach`], then waits for the app's
    /// single [`Self::next_event`] loop to finish applying all earlier events.
    /// Run outside that loop. A new screen for this session can then attach
    /// without receiving its predecessor's queued replay, even if the daemon
    /// refused the detach (the local follow is gone either way).
    pub async fn end_follow(&self, machine: &str, session: &str) {
        let _ = self.detach(machine, session).await;
        let (done, drained) = oneshot::channel();
        let _ = lock(&self.inner.machines)
            .events
            .0
            .send(Delivery::Drained(done));
        let _ = drained.await;
    }

    /// Fetch one page for the window the reader saw. The updated timeline
    /// arrives in order with live changes, never via the request's return.
    /// A stale or already pending request does nothing.
    ///
    /// # Errors
    ///
    /// The machine or session is unavailable, or the daemon refused the page.
    pub async fn load_earlier(
        &self,
        machine: &str,
        session: &str,
        key: u64,
    ) -> Result<(), ClientError> {
        let link = self.inner.machine(machine)?;
        // Cancelling the future also releases its claim on this page.
        let claim = Arc::new(());
        let (daemon, through) = {
            let mut state = link.state();
            let daemon = state.daemon.clone().ok_or(ClientError::Closed)?;
            let open = state.open(session)?;
            if open.attached_on.is_none() || !open.caught_up() {
                return Err(ClientError::Closed);
            }
            let Some(through) = open.session.earlier().cloned() else {
                return Ok(());
            };
            if open.transcript.earlier() != Some(key) || open.loading.upgrade().is_some() {
                return Ok(());
            }
            open.loading = Arc::downgrade(&claim);
            (daemon, through)
        };
        let result = daemon.history(&SessionId::from(session), &through).await;
        let mut state = link.state();
        let Some((events, open)) = state.session(session) else {
            return Ok(());
        };
        if open.attached_on.is_none() || !open.loading.ptr_eq(&Arc::downgrade(&claim)) {
            return Ok(());
        }
        open.loading = Weak::new();
        let page = match result {
            Ok(page) => page,
            Err(rho_ui_core::HistoryError::Daemon(error)) => return Err(error.into()),
            // Like desktop, wait for the rewind's replay rather than racing
            // a second attach against the one the session already owns.
            Err(rho_ui_core::HistoryError::Moved) => return Err(ClientError::HistoryMoved),
        };
        if let Some(added) = open.session.prepend_history(page) {
            open.surfaces.sync(&mut open.session);
            note_surfaces(events, machine, session, open);
            let page = open.transcript.prepend(&open.session, added, key);
            open.shown_state = Some(page.state.clone());
            events.send(ClientEvent::TimelinePrepended {
                machine: machine.to_owned(),
                session: session.to_owned(),
                page,
            });
        }
        let handed_off = open.transcript.handed_off();
        drop(state);
        if handed_off {
            link.read_models(&self.inner, settings::ModelRead::List);
        }
        Ok(())
    }

    /// An attached session's timeline: its rows and turns as the events
    /// last told them, each row as its entries stand now, with its turn's
    /// state as last told and the requests open now. Until the first
    /// attach's replay catches up it has no rows; while a later attach
    /// replays, it keeps the rows the session showed before, and the turn
    /// that ran shows the daemon's time so far, as rho-ui's desktop does.
    ///
    /// # Errors
    ///
    /// [`ClientError::NotAttached`].
    pub fn timeline(&self, machine: &str, session: &str) -> Result<SessionTimeline, ClientError> {
        let link = self.inner.machine(machine)?;
        let mut state = link.state();
        let open = state.open(session)?;
        Ok(open.timeline())
    }

    /// Why `session`'s runtime takes no attachments, in the daemon's
    /// words; `None` when it does, or before the daemon has said.
    pub fn attachments_refused(&self, machine: &str, session: &str) -> Option<String> {
        let link = self.inner.machine(machine).ok()?;
        let state = link.state();
        state
            .sessions
            .get(session)?
            .session
            .engine()
            .unavailable(Capability::Attachments)
            .map(str::to_owned)
    }

    /// Sends `text` and `attachments` as a prompt to `session`, named
    /// `key`. Returns once its turn began; the turn streams as events. One
    /// the connection cuts off goes again with `key` once the session is
    /// followed again, until the daemon answers or the session is let go.
    /// One to a session not followed isn't retried. One to a subagent's
    /// session the client observes ([`Self::attach`]) attaches it first,
    /// as rho-ui's desktop follows a subagent up.
    ///
    /// # Errors
    ///
    /// [`ClientError::Busy`] when a turn runs (steer it instead), or a
    /// subagent's run writes the session, which is observed on then;
    /// [`ClientError::Unsupported`] for an ended subagent's that rho can't
    /// continue;
    /// [`ClientError::InvalidAttachment`] when one can't go,
    /// [`ClientError::Unsupported`] when the session's runtime takes text
    /// alone, or as the daemon refuses. Attachments over the daemon's
    /// message limit are refused before any of the prompt is written.
    pub async fn prompt(
        &self,
        machine: &str,
        session: &str,
        text: &str,
        attachments: Vec<OutgoingAttachment>,
        key: &PromptKey,
    ) -> Result<(), ClientError> {
        self.send_prompt(machine, session, prompt_for(text, attachments)?, key)
            .await
    }

    /// Send a reply as a prompt, including while a model switch waits.
    ///
    /// # Errors
    /// As for [`Self::prompt`], or if the target is not this private chat.
    pub async fn reply(
        &self,
        machine: &str,
        session: &str,
        text: &str,
        attachments: Vec<OutgoingAttachment>,
        key: &PromptKey,
        reply: &crate::Reply,
    ) -> Result<(), ClientError> {
        self.check_reply(machine, session, reply)?;
        let prompt = prompt_for(text, attachments)?.with_about(reply.about().clone());
        self.send_prompt(machine, session, prompt, key).await
    }
}

impl Client {
    fn check_reply(
        &self,
        machine: &str,
        session: &str,
        reply: &crate::Reply,
    ) -> Result<(), ClientError> {
        let link = self.inner.machine(machine)?;
        let mut state = link.state();
        if !reply.belongs_to(machine, session)
            || state.open(session)?.transcript.chat_kind() != Some(rho_ui_core::chat::Chat::Private)
        {
            return Err(ClientError::Unsupported {
                message: "Reply belongs to another chat".into(),
            });
        }
        if !state
            .daemon
            .as_ref()
            .ok_or(ClientError::Closed)?
            .info()
            .prompt_about()
        {
            return Err(ClientError::Unsupported {
                message: "Update Rho to reply.".into(),
            });
        }
        Ok(())
    }

    async fn send_prompt(
        &self,
        machine: &str,
        session: &str,
        prompt: rho_ui_core::Prompt,
        key: &PromptKey,
    ) -> Result<(), ClientError> {
        let link = self.inner.machine(machine)?;
        let with_attachments = !prompt.attachments().is_empty();
        let id = SessionId::from(session);
        let followed = link.state().writable(session)?;
        let sent_after = link
            .state()
            .sessions
            .get(session)
            .and_then(|open| open.session.ended_turn().cloned());
        let _joined = link.join(&self.inner, session, followed)?;
        let turn = link
            .send_with_retry(machine, session, followed, |daemon| {
                let (id, prompt) = (id.clone(), prompt.clone());
                async move {
                    if with_attachments {
                        if let Some(message) = self.attachments_refused(machine, session) {
                            return Ok(SendOutcome::Refused(ClientError::Unsupported { message }));
                        }
                    }
                    if prompt.about().is_some() {
                        if key.1.set(true).is_err() {
                            return Ok(match daemon.prompt_known(&id, &key.0).await? {
                                Some(receipt) => SendOutcome::Sent(receipt),
                                None => SendOutcome::Refused(ClientError::Busy {
                                    message: "Message no longer queued".into(),
                                }),
                            });
                        }
                        daemon
                            .prompt_during(&id, &prompt, &key.0, During::Steer)
                            .await
                            .map(SendOutcome::Sent)
                    } else {
                        daemon
                            .prompt(&id, &prompt, &key.0)
                            .await
                            .map(SendOutcome::Sent)
                    }
                }
            })
            .await?;
        let turn = match turn {
            SendOutcome::Sent(turn) => turn,
            SendOutcome::Refused(error) => return Err(error),
        };
        if let rho_ui_core::Prompted::Began(turn) = turn {
            link.change_open(&self.inner, session, |open| {
                open.session.turn_began(&turn, sent_after.as_ref());
            });
        }
        // A session's first prompt saves it, and a turn that starts and
        // ends between two job reads changes no work under way: listed
        // again, as rho-ui's desktop lists once a prompt was taken.
        link.relist.now.notify_one();
        Ok(())
    }
}

#[uniffi::export]
impl Client {
    /// Whether Rho still knows a kept message after losing its reply.
    ///
    /// # Errors
    /// When the machine cannot answer, keep the original submission.
    pub async fn steer_known(
        &self,
        machine: &str,
        session: &str,
        key: &PromptKey,
    ) -> Result<bool, ClientError> {
        Ok(self
            .daemon(machine)?
            .prompt_known(&SessionId::from(session), &key.0)
            .await?
            .is_some())
    }

    /// Whether a steer now goes into the session queue. A pending switch
    /// must go before the next turn, so its steers use the current turn only.
    pub fn keeps_steers(&self, machine: &str, session: &str) -> bool {
        self.daemon(machine)
            .is_ok_and(|daemon| daemon.info().keeps_steers())
            && !self
                .sending_settings(machine, session)
                .is_some_and(|s| s.waiting)
    }

    /// Whether machine `machine`'s daemon takes attachments in a steer.
    /// Disconnected, or unknown, reads as not taking them.
    pub fn steers_with_attachments(&self, machine: &str) -> bool {
        self.daemon(machine)
            .is_ok_and(|daemon| daemon.info().steers_with_attachments())
    }

    /// Adds `text` and `attachments` to the running turn of `session`,
    /// which reads it at its next model request. After a cut, asks about a
    /// message the daemon keeps, never resends it. With an older daemon or
    /// a pending model change, retries the original steer instead. Reuse
    /// `key` and the original turn for another try.
    ///
    /// # Errors
    ///
    /// [`ClientError::Busy`] when no turn takes it,
    /// [`ClientError::Busy`] or [`ClientError::NotAttached`] for a
    /// subagent's session the client observes, which takes a prompt alone,
    /// once its run ended, as the desktop's does,
    /// [`ClientError::Unsupported`] when the daemon steers with text alone
    /// or the session's runtime takes text alone, or as the daemon refuses.
    /// Attachments over the daemon's message limit are refused before any
    /// of the steer is written.
    pub async fn steer(
        &self,
        machine: &str,
        session: &str,
        text: &str,
        attachments: Vec<OutgoingAttachment>,
        key: &PromptKey,
        turn: Option<Arc<crate::TurnKey>>,
    ) -> Result<(), ClientError> {
        let link = self.inner.machine(machine)?;
        let with_attachments = !attachments.is_empty();
        let id = SessionId::from(session);
        let prompt = prompt_for(text, attachments)?;
        let turn = turn.as_ref().map(|key| &key.0);
        let followed = link.state().writable(session)?;
        let switching = self
            .sending_settings(machine, session)
            .is_some_and(|s| s.waiting);
        let sent = link
            .send_with_retry(machine, session, followed, |daemon| {
                let (id, prompt) = (id.clone(), prompt.clone());
                async move {
                    if with_attachments {
                        if let Some(message) = self.attachments_refused(machine, session) {
                            return Ok(SendOutcome::Refused(ClientError::Unsupported { message }));
                        }
                        if !daemon.info().steers_with_attachments() {
                            return Ok(SendOutcome::Refused(ClientError::Unsupported {
                                message: "this daemon steers with text alone".to_owned(),
                            }));
                        }
                    }
                    // Stay on the original path, even across a change of daemon or model.
                    let keep = daemon.info().keeps_steers() && !switching;
                    let first = key.1.set(keep).is_ok();
                    if key.1.get() == Some(&true) {
                        if first {
                            daemon
                                .prompt_during(&id, &prompt, &key.0, During::Steer)
                                .await?;
                        } else if daemon.prompt_known(&id, &key.0).await?.is_none() {
                            return Ok(SendOutcome::Refused(ClientError::Busy {
                                message: "Message no longer queued".into(),
                            }));
                        }
                        return Ok(SendOutcome::Sent(None));
                    }
                    daemon
                        .steer(&id, &prompt, &key.0, turn)
                        .await
                        .map(|sent| SendOutcome::Sent(Some(sent)))
                }
            })
            .await?;
        let sent = match sent {
            SendOutcome::Sent(Some(sent)) => sent,
            SendOutcome::Sent(None) => return Ok(()),
            SendOutcome::Refused(error) => return Err(error),
        };
        if let Some(open) = link.state().sessions.get_mut(session) {
            open.session.steer_sent(sent, prompt);
        }
        Ok(())
    }

    /// Stops `session`'s running turn, or the model change that writes its
    /// summary between turns, if any. Returns unread text for the draft.
    /// If the connection drops mid-removal, this waits for the session to
    /// attach again, even when the reader has to reopen it first.
    ///
    /// # Errors
    ///
    /// As the daemon refuses.
    #[uniffi::method(default(shown = None))]
    pub async fn stop(
        &self,
        machine: &str,
        session: &str,
        shown: Option<crate::RunningTurn>,
    ) -> Result<crate::StoppedDraft, ClientError> {
        self.stop_keeping(machine, session, shown, |_| true).await
    }
}

impl Client {
    /// As [`Self::stop`], giving `keep` the whole draft before any of it
    /// leaves the queue: the app may end before the answer. If `keep` can't
    /// save it (`false`), it all stays in the queue.
    ///
    /// # Errors
    ///
    /// As [`Self::stop`].
    pub async fn stop_keeping(
        &self,
        machine: &str,
        session: &str,
        shown: Option<crate::RunningTurn>,
        keep: impl FnOnce(&crate::StoppedDraft) -> bool,
    ) -> Result<crate::StoppedDraft, ClientError> {
        let link = self.inner.machine(machine)?;
        let mut changes = link.changes.subscribe();
        let (daemon, write) = link.daemon_for_write(machine)?;
        let followed = link.state().writable(session)?;
        let shown = match shown {
            Some(turn) => turn,
            None => match self.timeline(machine, session)?.state {
                crate::TurnState::Running { turn } | crate::TurnState::NeedsYou { turn } => turn,
                _ => {
                    self.stop_handoff(&link, &daemon, session).await?;
                    return Ok(crate::StoppedDraft::default());
                }
            },
        };
        let turn = shown.key.as_ref().map(|key| &key.0);
        let id = SessionId::from(session);
        daemon.cancel(&id, turn).await?;
        let Some(turn) =
            turn.filter(|_| daemon.info().keeps_steers() && followed != SendSession::Loose)
        else {
            return Ok(crate::StoppedDraft::default());
        };
        // Cancellation answers before the turn ends. A later turn may
        // already have started, in which case this stop held nothing.
        let waiting: Vec<_> = loop {
            {
                let mut state = link.state();
                if state.writable(session)? != followed || state.daemon.is_none() {
                    return Err(ClientError::Closed);
                }
                let current = &state.open(session)?.session;
                if current.running_turn().or(current.ended_turn()) != Some(turn) {
                    return Ok(crate::StoppedDraft::default());
                }
                let queue = current.queue();
                if current.ended_turn() == Some(turn) && (queue.held || queue.messages.is_empty()) {
                    break queue
                        .take_back_stopped()
                        .filter(|m| m.steer && m.attachments == 0)
                        .cloned()
                        .collect();
                }
            }
            changes.changed().await.map_err(|_| ClientError::Closed)?;
        };
        let stopped = |messages: &[(_, rho_ui_core::Prompt)]| {
            let mut draft = rho_ui_core::Prompt::default();
            for (_, message) in messages {
                draft.append(message.clone());
            }
            let reply = rho_ui_core::chat::quote(draft.about())
                .map(|about| Arc::new(crate::Reply::new(machine, session, about.clone())));
            crate::StoppedDraft {
                text: draft.into_parts().0,
                reply,
            }
        };
        let mut messages = Vec::new();
        for item in waiting {
            // The queue only lists a one-line excerpt. Leave anything the
            // composer can't represent with the session.
            let Ok(message) = daemon.read_waiting(&id, &item).await else {
                continue;
            };
            if message.attachments().is_empty() {
                messages.push((item.turn, message));
            }
        }
        if messages.is_empty() || !keep(&stopped(&messages)) {
            return Ok(crate::StoppedDraft::default());
        }
        let mut removed = Vec::new();
        for (turn, message) in messages {
            match daemon.remove_queued(&id, &turn).await {
                Ok(rho_ui_core::Unqueued::Removed) => removed.push((turn, message)),
                Err(DaemonError::Closed | DaemonError::Stopping(_)) => {
                    // Back ends the follow, not the draft. Wait for a fresh replay.
                    let generation = write.generation;
                    drop(daemon);
                    drop(write);
                    if link
                        .restore_after_reconnect(session, &turn, generation, &mut changes)
                        .await
                    {
                        removed.push((turn, message));
                    }
                    break;
                }
                _ => (),
            }
        }
        Ok(stopped(&removed))
    }
}

#[uniffi::export]
impl Client {
    /// Answers request `input` of attached `session` with `reply`. A
    /// request another client answered first counts as answered. One the
    /// connection cuts off goes again once the session is followed again,
    /// until the daemon answers or the session is let go. One to a session
    /// not followed isn't retried.
    ///
    /// # Errors
    ///
    /// [`ClientError::UnknownInput`] for a request the session doesn't have
    /// open, [`ClientError::InvalidAnswer`] for a reply its form doesn't
    /// take, [`ClientError::Busy`] or [`ClientError::NotAttached`] for a
    /// subagent's session the client observes, whose questions are its
    /// run's, or as the daemon refuses: the request stays open then.
    pub async fn answer(
        &self,
        machine: &str,
        session: &str,
        input: u64,
        reply: InputReply,
    ) -> Result<(), ClientError> {
        let link = self.inner.machine(machine)?;
        let (id, answer, followed) = {
            let mut state = link.state();
            let followed = state.writable(session)?;
            let open = state.open(session)?;
            let request = open
                .request(input)
                .ok_or(ClientError::UnknownInput { input })?;
            (request.id(), answer_for(request.form(), reply)?, followed)
        };
        let session_id = SessionId::from(session);
        link.send_with_retry(machine, session, followed, |daemon| {
            let (session_id, answer) = (session_id.clone(), answer.clone());
            async move { daemon.answer(&session_id, id, &answer).await }
        })
        .await?;
        link.change_open(&self.inner, session, |open| {
            open.session.close_input(id);
        });
        Ok(())
    }

    /// Changes control `target` of surface `surface` of attached `session`
    /// as `edit` says, in the app alone: the session hears of it with the
    /// next button that sends it. Returns the surface as it then stands,
    /// checks and all, which also comes as [`ClientEvent::SurfaceChanged`];
    /// `None` if nothing changed, as when the control went or doesn't take
    /// the edit.
    ///
    /// # Errors
    ///
    /// [`ClientError::NotAttached`].
    pub fn edit_surface(
        &self,
        machine: &str,
        session: &str,
        surface: &str,
        target: &SurfaceTarget,
        edit: SurfaceEdit,
    ) -> Result<Option<Surface>, ClientError> {
        let link = self.inner.machine(machine)?;
        let mut state = link.state();
        let (events, open) = state.followed(session)?;
        open.surfaces.edit(surface, target, edit);
        let changed = note_surfaces(events, machine, session, open);
        Ok(changed.into_iter().find(|changed| changed.id == surface))
    }

    /// Forget obscured edits on leaving this showing, including hidden fields.
    /// A page being dismissed after a new call must not clear its successor.
    pub fn leave_surface(
        &self,
        machine: &str,
        session: &str,
        surface: &str,
        call: &str,
    ) -> Option<Surface> {
        let link = self.inner.machine(machine).ok()?;
        let mut state = link.state();
        let (events, open) = state.session(session)?;
        open.surfaces.leave(surface, call);
        note_surfaces(events, machine, session, open)
            .into_iter()
            .find(|s| s.id == surface)
    }

    /// Presses button `target` of surface `surface` at the revision the user saw,
    /// and returns the links it opens, already checked. An event goes to
    /// the session: this returns once the daemon took it, and the surface's
    /// buttons wait meanwhile. One the daemon refuses because the session no
    /// longer has the surface leaves the surface stale. It is sent once: if
    /// the connection closes before the answer, the session may have it,
    /// and only the person can say whether to press again.
    ///
    /// # Errors
    ///
    /// [`ClientError::SurfaceRefused`] if it can't be pressed now or its
    /// action can't run, [`ClientError::Closed`] if the connection closed
    /// before the answer, [`ClientError::Busy`] or
    /// [`ClientError::NotAttached`] for a subagent's session the client
    /// observes, or as the daemon refuses.
    pub async fn press_surface(
        &self,
        machine: &str,
        session: &str,
        surface: &str,
        target: &SurfaceTarget,
        revision: u64,
    ) -> Result<Vec<String>, ClientError> {
        let link = self.inner.machine(machine)?;
        let (pressed, writable, serial) = {
            let mut state = link.state();
            let writable = state.writable(session);
            let (events, open) = state.followed(session)?;
            let serial = open.serial;
            let pressed = open
                .surfaces
                .press(surface, target, revision, &open.session);
            note_surfaces(events, machine, session, open);
            (pressed?, writable, serial)
        };
        let Some(sending) = pressed.send else {
            return Ok(pressed.open);
        };
        let sent = async {
            let mut changes = link.changes.subscribe();
            let (daemon, _write) = link
                .send_ready(machine, session, writable?, &mut changes)
                .await?;
            let id = SessionId::from(session);
            match daemon.surface_action(&id, &sending.action).await {
                Ok(()) => Ok(true),
                Err(SurfaceActionError::Stale(_)) => Ok(false),
                // A refusal may quote the values the action just sent.
                Err(SurfaceActionError::Failed(_)) => Err(ClientError::SurfaceRefused {
                    message: "couldn't send the form".to_owned(),
                }),
            }
        }
        .await;
        let mut state = link.state();
        // Not for a later follow of the session, whose surfaces are others.
        if let Some((events, open)) = state
            .session(session)
            .filter(|(_, open)| open.serial == serial)
        {
            open.surfaces.sent(sending, &sent, &open.session);
            note_surfaces(events, machine, session, open);
        }
        sent.map(|_| pressed.open)
    }

    /// The bytes of image `image` of attached `session`, as a row names
    /// it, for the app to decode at the size it shows: one an entry holds
    /// at once, and a file a message names read on the machine, from the
    /// session's folder when relative, one read at a time. The app fetches
    /// each as it comes into view.
    ///
    /// # Errors
    ///
    /// [`ImageError::Refused`] for one that can't be shown, and
    /// [`ImageError::Unread`] for one that may be once fetched again: the
    /// machine isn't connected, the session isn't attached, or no file is
    /// there yet.
    pub async fn image(
        &self,
        machine: &str,
        session: &str,
        image: ImageRef,
    ) -> Result<Vec<u8>, ImageError> {
        let link = self.inner.machine(machine)?;
        let src = match image {
            ImageRef::Held {
                entry,
                index,
                bytes,
                hash,
            } => return self.held(machine, session, entry, index, (bytes, hash)),
            ImageRef::Surface { surface, hash } => {
                return link.state().open(session)?.surfaces.picture(&surface, hash);
            }
            // The entry only tells one message's file from another's.
            ImageRef::File { src, .. } => src,
        };
        let daemon = link.daemon(machine)?;
        let folder = link
            .state()
            .open(session)?
            .workspace
            .clone()
            .ok_or_else(|| ClientError::NotAttached {
                session: session.to_owned(),
            })?;
        // One at a time, as the desktop reads a view's pictures, so a
        // transcript's images don't hold up the rest the connection
        // carries.
        let _turn = link.reads.lock().await;
        image::read_file(daemon.host().cloned(), &folder, &src).await
    }
}

/// The exact single-session mark shown for a move before any other client can change it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UndoMove {
    key: SessionKey,
    pairing: u64,
    mark: rho_ui_core::SessionMark,
    /// The inverse offered for this mark.
    pub step: SessionMove,
}

impl Client {
    /// Read a literal video fence on the machine of the attached session.
    ///
    /// # Errors
    /// Returns a display-safe reason if the fence or the connection is unavailable.
    pub async fn video(
        &self,
        machine: &str,
        session: &str,
        fence: &str,
        limit: u64,
    ) -> Result<rho_ui_core::HostFile, &'static str> {
        let path = rho_ui_core::video_path(fence).ok_or("Unsupported video path.")?;
        let offline = "Machine disconnected.";
        let link = self.inner.machine(machine).map_err(|_| offline)?;
        let _turn = link.reads.lock().await;
        let daemon = link.daemon(machine).map_err(|_| offline)?;
        let host = daemon
            .host()
            .ok_or("Needs Rho 3.11 or later on the machine.")?;
        let folder = link
            .state()
            .open(session)
            .ok()
            .and_then(|open| open.workspace.clone())
            .ok_or("Session unavailable.")?;
        host.read(&folder, path, limit)
            .await
            .map_err(|_| "Couldn’t read video.")
    }

    /// A route or the foreground returned. Wake only machines between tries:
    /// unlike a resume this neither starts a suspended link nor retries a refusal.
    pub fn retry_waiting(&self) {
        for machine in self.inner.machines() {
            machine.retry.notify_waiters();
        }
    }

    /// Like [`Self::move_session`], returning an inverse for a reversible single move.
    /// When undoing, pass the original mark so a newer change wins.
    ///
    /// # Errors
    /// As [`Self::move_session`], or if this move is no longer available.
    pub async fn move_with_undo(
        &self,
        machine: &str,
        session: &str,
        to: SessionMove,
        undo: Option<UndoMove>,
    ) -> Result<Option<UndoMove>, ClientError> {
        // Every machine's write is counted before the first begins, so a
        // suspend can't fall between one family's marks.
        let (writes, undo) = {
            let mut machines = lock(&self.inner.machines);
            let starter =
                machines
                    .entries
                    .get(machine)
                    .ok_or_else(|| ClientError::UnknownMachine {
                        machine: machine.to_owned(),
                    })?;
            if starter.list_state != Some(ListState::Current) {
                return Err(ClientError::NotConnected {
                    machine: machine.to_owned(),
                });
            }
            let pairing = starter.link.pairing;
            let sessions = &machines.sessions;
            let row = sessions.listing().rows.iter().find(|r| {
                r.machine == machine && r.id == session && !r.heard_only && r.moves.contains(&to)
            });
            let changed = || ClientError::Busy {
                message: "Session changed".into(),
            };
            let row = row.ok_or_else(changed)?;
            let marks = sessions.marks(machine, session, to);
            let single = matches!(&marks[..], [(_, entries)] if entries.len() == 1 && entries[0].0.as_str() == session);
            if undo.as_ref().is_some_and(|expected| {
                !single
                    || expected.pairing != pairing
                    || expected.key != session_key(machine, session)
                    || expected.step != to
                    || sessions.mark(&expected.key) != Some(expected.mark)
            }) {
                return Err(changed());
            }
            // Only a snooze carries its exact value to the daemon. Pin and Settle
            // get timestamps on the daemon's clock, not the phone's.
            let reversible = matches!(to, SessionMove::Snooze { .. })
                && single
                && undo.is_none()
                && !row.moves.contains(&SessionMove::Restore);
            let mut writes = Vec::new();
            for (id, marks) in marks {
                let entry = machines
                    .entries
                    .get(&id)
                    .filter(|entry| entry.list_state == Some(ListState::Current))
                    .ok_or_else(|| ClientError::NotConnected {
                        machine: id.clone(),
                    })?;
                let (daemon, write) = entry.link.daemon_for_write(&id)?;
                writes.push((Arc::clone(&entry.link), daemon, write, marks));
            }
            for (link, _, _, marks) in &writes {
                machines.sessions.show_marks(&link.id, marks);
            }
            machines.emit_list();
            let key = session_key(machine, session);
            let undo = machines
                .sessions
                .mark(&key)
                .filter(|_| reversible)
                .map(|mark| UndoMove {
                    mark,
                    key,
                    pairing,
                    step: SessionMove::Restore,
                });
            (writes, undo)
        };
        let mut marked = Ok(());
        for (link, daemon, write, marks) in writes {
            let on = self.inner.mark_on(&link, &daemon, marks).await;
            drop(write);
            marked = marked.and(on);
        }
        marked?;
        Ok(undo.filter(|expected| {
            lock(&self.inner.machines).sessions.mark(&expected.key) == Some(expected.mark)
        }))
    }

    /// As [`Self::connect`], to a bridge target a test built, such as one
    /// with a quick heartbeat.
    #[cfg(feature = "test-support")]
    pub fn connect_bridge(&self, id: &str, target: BridgeTarget) {
        self.connect_target(id, target, PushOwnership::default());
    }

    /// Changes how long a redial waits between tries, and how long a first
    /// connect keeps trying: for tests.
    #[cfg(feature = "test-support")]
    pub fn set_timing(&self, redial_wait: std::time::Duration, first_connect: std::time::Duration) {
        *lock(&self.inner.timing) = link::Timing {
            redial_wait,
            first_connect,
        };
    }

    /// Changes how often an active join polls the vouching machine's links:
    /// for tests.
    #[cfg(feature = "test-support")]
    pub fn set_join_poll(&self, interval: std::time::Duration) {
        *lock(&self.inner.join_poll) = interval;
    }

    /// The connection to machine `id`, for a call to its daemon.
    pub(crate) fn daemon(&self, id: &str) -> Result<Daemon, ClientError> {
        self.inner.machine(id)?.daemon(id)
    }

    pub(crate) fn bots_snapshot(&self) -> Vec<MachineBotEntry> {
        lock(&self.inner.machines).bots.snapshot()
    }

    /// The connection to machine `id`, together with its pairing generation.
    pub(crate) fn daemon_with_pairing(&self, id: &str) -> Result<(u64, Daemon), ClientError> {
        let link = self.inner.machine(id)?;
        Ok((link.pairing, link.daemon(id)?))
    }

    pub(crate) fn daemon_for_write(&self, id: &str) -> Result<(Daemon, WriteLease), ClientError> {
        self.inner.machine(id)?.daemon_for_write(id)
    }

    /// Takes pairing `pairing`'s connection for one write. A pairing
    /// removed or replaced meanwhile reads as an unknown machine rather
    /// than writing through the machine now under its ID.
    pub(crate) fn daemon_for_pairing_write(
        &self,
        id: &str,
        pairing: u64,
    ) -> Result<(Arc<MachineLink>, Daemon, WriteLease), ClientError> {
        let link = self.inner.machine(id)?;
        if link.pairing != pairing {
            return Err(ClientError::UnknownMachine {
                machine: id.to_owned(),
            });
        }
        let (daemon, write) = link.daemon_for_write(id)?;
        Ok((link, daemon, write))
    }

    fn connect_machine(
        &self,
        machine: &Machine,
        ownership: PushOwnership,
    ) -> Result<(), ClientError> {
        let address = BridgeAddress::parse(&machine.address).map_err(|message| {
            ClientError::InvalidAddress {
                message: message.to_owned(),
            }
        })?;
        let token = machine
            .token
            .parse()
            .map_err(|_| ClientError::InvalidToken)?;
        self.connect_target(
            &machine.id,
            BridgeTarget::with_token(address, token),
            ownership,
        );
        Ok(())
    }

    fn connect_target(&self, id: &str, target: BridgeTarget, ownership: PushOwnership) {
        let (commands, received) = mpsc::unbounded_channel();
        let mut machines = lock(&self.inner.machines);
        // One step, so two connects of one ID can't both keep a machine.
        let replaced = machines.remove(id);
        if replaced.is_some() {
            // Same fence as [`Self::remove`]: queued events of the old
            // pairing stay behind this acknowledgement, whether or not
            // the replacement keeps the credential.
            machines.events.send(ClientEvent::MachineRemoved {
                machine: id.to_owned(),
            });
        }
        let mut push_writes = Arc::new(AsyncMutex::new(ownership));
        let retirement = replaced.map(|link| {
            let same = matches!(&link.target, DaemonTarget::Bridge(old) if old == &target);
            if same {
                // A reconnect of the same device must not unregister it.
                // The in-flight write still gets a bounded chance to
                // finish, so a reusable credential can confirm ownership.
                push_writes = Arc::clone(&link.push_writes);
            }
            (machines.retire_push(link), same)
        });
        machines
            .retiring
            .retain(|(_, done)| done.has_changed().is_ok());
        let predecessors = machines
            .retiring
            .iter()
            .filter(|(address, _)| address == target.address())
            .map(|(_, done)| done.clone())
            .collect();
        let (changes, _) = watch::channel(0);
        let machine = Arc::new(MachineLink {
            id: id.to_owned(),
            pairing: self.inner.next_pairing.fetch_add(1, Ordering::Relaxed),
            target: DaemonTarget::Bridge(target),
            commands,
            retry: Notify::new(),
            task: Mutex::new(None),
            relist: session_list::Relist::default(),
            pull_request_events: Mutex::new(HashMap::new()),
            state: Mutex::new(LinkState::new(machines.link_events())),
            changes,
            reads: AsyncMutex::new(()),
            icon_reads: AsyncMutex::new(()),
            terminals: Mutex::default(),
            push_writes,
            predecessors,
        });
        let task = self.inner.spawn(link::drive(
            Arc::clone(&self.inner),
            Arc::clone(&machine),
            received,
        ));
        *lock(&machine.task) = Some(task);
        machines.entries.insert(
            id.to_owned(),
            Entry {
                link: machine,
                list_state: None,
                daemon_id: None,
            },
        );
        drop(machines);
        if let Some(((link, done), same)) = retirement {
            if same {
                link.retire_completing_push(&self.inner, done);
            } else {
                link.retire_unregistering_push(&self.inner, done);
            }
        }
    }
}

impl Default for Client {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        for machine in self.inner.machines() {
            if let Some(task) = lock(&machine.task).take() {
                task.abort();
            }
        }
        if let Some(runtime) = self.runtime.take() {
            runtime.shutdown_background();
        }
    }
}

/// `reply` as an answer to a request of `form`.
fn answer_for(form: &Form, reply: InputReply) -> Result<Answer, ClientError> {
    let invalid = |message: &str| ClientError::InvalidAnswer {
        message: message.to_owned(),
    };
    match (form, reply) {
        (Form::Choices { choices, .. }, InputReply::Choice { id, text }) => choices
            .iter()
            .find(|choice| choice.id() == id)
            .map(|choice| choice.answer(&text))
            .ok_or_else(|| invalid("the request offers no such choice")),
        (Form::Questions(_), InputReply::Questions { answers }) => {
            Ok(Answer::questions(answers.into_iter().collect()))
        }
        (Form::Questions(questions), InputReply::Decline) => Ok(questions.decline.answer("")),
        (Form::Secret { name, .. }, InputReply::Secret { value }) => {
            Answer::secret(&value).map_err(|refusal| invalid(&refusal.message(name)))
        }
        (Form::Secret { decline, .. }, InputReply::Decline) => Ok(decline.answer("")),
        (Form::Unsupported, _) => Err(invalid("answer it on the desktop")),
        _ => Err(invalid("the request isn't answered that way")),
    }
}

/// How often the session list is rebuilt with nothing read: shelves place
/// sessions by how long they have been quiet and when a snooze wakes, so
/// time alone moves them.
// rho-ui-core: rho-ui's sidebar keeps this tick (`sidebar.rs` `TICK`).
const LIST_TICK: Duration = Duration::from_secs(30);

/// Rebuilds the session list every [`LIST_TICK`], as long as the client
/// lasts, sending it when time moved a session.
async fn tick(inner: Weak<Inner>) {
    loop {
        tokio::time::sleep(LIST_TICK).await;
        let Some(inner) = inner.upgrade() else { return };
        lock(&inner.machines).emit_list();
    }
}

/// What the client's background work shares.
pub(crate) struct Inner {
    handle: tokio::runtime::Handle,
    pub(crate) machines: Mutex<Machines>,
    next_pairing: AtomicU64,
    pub(crate) timing: Mutex<link::Timing>,
    join_poll: Mutex<Duration>,
}

impl Inner {
    pub(crate) fn join_poll_interval(&self) -> Duration {
        *lock(&self.join_poll)
    }
}

#[expect(
    clippy::large_enum_variant,
    reason = "keep ordinary events inline as before instead of allocating each one for a rare drain marker"
)]
enum Delivery {
    Event(ClientEvent),
    Drained(oneshot::Sender<()>),
}

/// Where the app's events go. Each lock's data holds one, and an event is
/// sent only through the data the lock guards, while it is held: two
/// producers can't send what they saw in another order than they saw it.
/// The channel never blocks.
pub(crate) struct Events(mpsc::UnboundedSender<Delivery>);

impl Events {
    pub(crate) fn send(&self, event: ClientEvent) {
        let _ = self.0.send(Delivery::Event(event));
    }
}

/// Every machine, and the session list of all of them, whose events go
/// out under this lock. Taken before a machine's own state lock, never
/// while that is held.
pub(crate) struct Machines {
    pub(crate) events: Events,
    entries: BTreeMap<String, Entry>,
    /// A token belongs to its last writer on the bridge. A pairing must
    /// wait for retiring writers even if it gets a new local machine ID.
    retiring: Vec<(BridgeAddress, watch::Receiver<()>)>,
    sessions: Sessions,
    pub(crate) bots: Bots,
    pub(crate) joins: Joins,
    /// Persisted or learned daemon IDs for paired machines, keyed by local
    /// machine ID, including machines that have not connected in this process.
    pub(crate) known_daemons: BTreeMap<String, DaemonId>,
    /// Whether the app is in front ([`Client::set_focus`]).
    focus: Focus,
}

/// A session the person saw, whose daemon is to be told
/// ([`Inner::tell_seen`]).
struct Seen {
    key: SessionKey,
    daemon: Daemon,
}

/// One machine, and whether its part of the session list is current.
struct Entry {
    link: Arc<MachineLink>,
    list_state: Option<ListState>,
    daemon_id: Option<DaemonId>,
}

impl Machines {
    fn retire_push(&mut self, link: Arc<MachineLink>) -> (Arc<MachineLink>, watch::Sender<()>) {
        let (done, wait) = watch::channel(());
        if let DaemonTarget::Bridge(target) = &link.target {
            self.retiring.push((target.address().clone(), wait));
        }
        (link, done)
    }

    /// Forgets machine `id`, with its sessions, and tells the app what that
    /// changes of the list. Its link tells the app nothing more;
    /// [`MachineLink::retire`] it once this lock is released.
    fn remove(&mut self, id: &str) -> Option<Arc<MachineLink>> {
        let Entry { link, .. } = self.entries.remove(id)?;
        self.joins.dismiss(id);
        self.known_daemons.remove(id);
        link.silence();
        if self.bots.forget(id) {
            self.events.send(ClientEvent::BotsChanged {
                bots: self.bots.snapshot(),
            });
        }
        self.sessions.remove_machine(id);
        self.emit_list();
        Some(link)
    }

    pub(crate) fn contains(&self, id: &str) -> bool {
        self.entries.contains_key(id)
    }

    pub(crate) fn has_pairing(&self, id: &str, pairing: u64) -> bool {
        self.entries
            .get(id)
            .is_some_and(|entry| entry.link.pairing == pairing)
    }

    pub(crate) fn known_daemon_ids(&self) -> Vec<DaemonId> {
        let mut ids: Vec<DaemonId> = self.known_daemons.values().cloned().collect();
        for entry in self.entries.values() {
            if let Some(id) = &entry.daemon_id {
                if !ids.contains(id) {
                    ids.push(id.clone());
                }
            }
        }
        ids
    }

    pub(crate) fn connected_daemon(&self, id: &str) -> Option<Daemon> {
        self.entries
            .get(id)
            .and_then(|entry| entry.link.daemon(id).ok())
    }

    /// Whether `link` is machine `link.id`'s, not one removed or replaced.
    fn serves(&self, link: &Arc<MachineLink>) -> bool {
        (self.entries.get(&link.id)).is_some_and(|entry| Arc::ptr_eq(&entry.link, link))
    }

    fn on_connection(&self, machine: &Arc<MachineLink>, generation: u64) -> bool {
        self.serves(machine) && {
            let state = machine.state();
            state.daemon.is_some() && state.generation == generation
        }
    }

    /// Clears the Done of the session on screen, if its daemon can be told,
    /// and returns it, for [`Inner::tell_seen`]. One whose machine isn't
    /// connected shows Done until it is, as its daemon still says.
    fn see_on_screen(&mut self) -> Option<Seen> {
        let machine = self.sessions.on_screen()?.machine.as_str();
        let daemon = self.entries.get(machine)?.link.daemon(machine).ok()?;
        let key = self.sessions.see_on_screen()?;
        Some(Seen { key, daemon })
    }

    /// Records what open session `session` of `link`, this machine's, says
    /// of itself in its row, once its replay caught up on a connection and
    /// when that changed. Takes the link's lock after this one, as their
    /// order says, so the row gets the session as it stands, not as some
    /// caller saw it. Returns whether that changed the list.
    fn feed(&mut self, link: &MachineLink, session: &str) -> bool {
        let mut state = link.state();
        // An attach answered as the connection ended says nothing current.
        if state.daemon.is_none() {
            return false;
        }
        let Some(open) = (state.sessions.get_mut(session)).filter(|open| open.caught_up()) else {
            return false;
        };
        let live = open.live();
        if open.reported.as_ref() == Some(&live) {
            return false;
        }
        match self.sessions.set_live(&link.id, session, live.clone()) {
            Some(changed) => {
                open.reported = Some(live);
                changed
            }
            // Until it is listed, as before its machine's first read: the
            // next read or change tries again.
            None => false,
        }
    }

    /// As [`Self::see_on_screen`], while the app is in front: the person
    /// sees a turn that ends on screen then.
    fn see_in_focus(&mut self) -> Option<Seen> {
        match self.focus {
            Focus::Focused => self.see_on_screen(),
            Focus::Unfocused => None,
        }
    }

    /// Where a new machine's own events go, in order with these.
    fn link_events(&self) -> Events {
        Events(self.events.0.clone())
    }

    /// Rebuilds the list, and sends it whole if it changed, or a followed
    /// session's agents did.
    fn emit_list(&mut self) {
        // Each link's open sessions, taken under the Machines lock as the
        // lock order allows: the only record of what is followed.
        let mut followed = HashSet::new();
        for (machine, entry) in &self.entries {
            let state = entry.link.state();
            followed.extend(state.sessions.keys().map(|id| session_key(machine, id)));
        }
        let machines = self.entries.keys().map(String::as_str);
        if let Some(list) = self.sessions.rebuild(machines, &followed) {
            self.events.send(ClientEvent::SessionsChanged { list });
        }
    }

    /// Emits `BotsChanged`, feeds the updated bots into the session list,
    /// and emits `SessionsChanged` if the list changed.
    fn emit_bots(&mut self) {
        self.events.send(ClientEvent::BotsChanged {
            bots: self.bots.snapshot(),
        });
        if self.sessions.sync_bots(&self.bots) {
            self.emit_list();
        }
        self.refresh_bot_chats();
    }

    fn chat_seat(&self, machine: &str, session: &str) -> Option<crate::bot_chat::Seat> {
        use crate::bot_chat::Seat;
        self.bots.seat(machine, session).or_else(|| {
            if self.sessions.in_channel(machine, session) {
                Some(Seat::Channel(None))
            } else if !self.bots.roster_read(machine) {
                Some(Seat::Reading)
            } else {
                None
            }
        })
    }

    fn refresh_bot_chats(&mut self) {
        let seats: Vec<_> = self
            .entries
            .iter()
            .flat_map(|(machine, entry)| {
                let state = entry.link.state();
                state
                    .sessions
                    .keys()
                    .map(|session| {
                        (
                            machine.clone(),
                            session.clone(),
                            self.chat_seat(machine, session),
                        )
                    })
                    .collect::<Vec<_>>()
            })
            .collect();
        for (machine, session, seat) in seats {
            let Some(entry) = self.entries.get(&machine) else {
                continue;
            };
            let mut state = entry.link.state();
            let Some((events, open)) = state.session(&session) else {
                continue;
            };
            if !open.transcript.set_chat(seat) || !open.caught_up() {
                continue;
            }
            events.send(ClientEvent::TimelineChanged {
                machine: machine.clone(),
                session: session.clone(),
                change: open.transcript.chat_change(&open.session),
            });
        }
    }
}

impl Inner {
    pub(crate) fn spawn<F>(&self, future: F) -> JoinHandle<()>
    where
        F: Future<Output = ()> + Send + 'static,
    {
        self.handle.spawn(future)
    }

    fn machines(&self) -> Vec<Arc<MachineLink>> {
        lock(&self.machines)
            .entries
            .values()
            .map(|entry| Arc::clone(&entry.link))
            .collect()
    }

    /// Changes the session list with `change`, sends it if that changed
    /// what it shows, and returns what `change` did.
    fn change_list<T>(&self, change: impl FnOnce(&mut Sessions) -> T) -> T {
        let mut machines = lock(&self.machines);
        let changed = change(&mut machines.sessions);
        machines.emit_list();
        changed
    }

    /// Saves `marks`, of sessions of `machine`, in its daemon, one after
    /// another until one is refused, then lists its sessions again, as
    /// rho-ui's desktop does whatever the marks came to.
    async fn mark_on(
        &self,
        link: &Arc<MachineLink>,
        daemon: &Daemon,
        marks: Vec<(SessionId, NewSessionMark)>,
    ) -> Result<(), ClientError> {
        let marked = async {
            for (id, mark) in marks {
                daemon.mark_session(&id, mark).await?;
            }
            Ok(())
        }
        .await;
        link.relist.now.notify_one();
        marked
    }

    fn machine(&self, id: &str) -> Result<Arc<MachineLink>, ClientError> {
        lock(&self.machines)
            .entries
            .get(id)
            .map(|entry| Arc::clone(&entry.link))
            .ok_or_else(|| ClientError::UnknownMachine {
                machine: id.to_owned(),
            })
    }

    /// Takes a read of `machine`'s daemon, or why it failed, which keeps
    /// the list as last read, and tells the app what changed. Nothing, for
    /// a machine removed or replaced meanwhile.
    fn list_read(
        self: &Arc<Self>,
        machine: &Arc<MachineLink>,
        generation: u64,
        read: Result<Read, String>,
    ) {
        let mut machines = lock(&self.machines);
        if !machines.on_connection(machine, generation) {
            return;
        }
        let failed = match &read {
            Ok(read) => read.failed.clone(),
            Err(error) => Some(error.clone()),
        };
        let state = match failed {
            None => ListState::Current,
            Some(message) => ListState::Stale { message },
        };
        let entry = machines.entries.get_mut(&machine.id).expect("current link");
        let changed = entry.list_state.as_ref() != Some(&state);
        entry.list_state = Some(state.clone());
        let (seen, unasked) = if let Ok(read) = read {
            machines.sessions.read(&machine.id, read);
            machines.refresh_bot_chats();
            // An open session the read listed only now, and whether rho
            // continues each, as its row says now.
            let open: Vec<String> = machine.state().sessions.keys().cloned().collect();
            for session in &open {
                machine.read_continues(&machines.sessions, session);
                machines.feed(machine, session);
            }
            // A turn that ended on screen is seen, as on a focused desktop.
            let seen = machines.see_in_focus();
            let unasked = machines.sessions.take_unasked(&machine.id);
            machines.emit_list();
            (seen, unasked)
        } else {
            (None, Vec::new())
        };
        // Current follows the rows it certifies, even when an empty or
        // unchanged list produced no SessionsChanged event.
        if changed {
            machines.events.send(ClientEvent::SessionListState {
                machine: machine.id.clone(),
                state,
            });
        }
        drop(machines);
        if let Some(seen) = seen {
            self.tell_seen(seen);
        }
        if !unasked.is_empty() {
            self.read_projects(machine, generation, unasked);
        }
    }

    /// Sends the list held by `machines` if it changed, then, once the
    /// lock is released, tells the daemon of the session `seen`, if any
    /// ([`Self::tell_seen`]).
    fn emit_seen(self: &Arc<Self>, mut machines: MutexGuard<'_, Machines>, seen: Option<Seen>) {
        machines.emit_list();
        drop(machines);
        if let Some(seen) = seen {
            self.tell_seen(seen);
        }
    }

    /// Tells `seen.daemon` that the person saw session `seen.key`. If it
    /// doesn't hear, the session shows Done again, as its daemon still
    /// says, and nothing else tells the person.
    fn tell_seen(self: &Arc<Self>, seen: Seen) {
        let inner = Arc::downgrade(self);
        self.spawn(async move {
            let Seen { key, daemon } = seen;
            if daemon.see_session(&key.id).await.is_err() {
                if let Some(inner) = inner.upgrade() {
                    inner.change_list(|sessions| sessions.unheard(&key));
                }
            }
        });
    }

    /// Asks `link`'s daemon which project each of `folders` is in, and
    /// where it keeps the folders of sessions in none, and names them by it
    /// once it answers, apart from the list's reads, as rho-ui's desktop
    /// does (`workspaces.rs`): a slow answer holds up no read. A daemon that
    /// fails to leaves them named by their folders until its next connection
    /// asks again.
    fn read_projects(
        self: &Arc<Self>,
        link: &Arc<MachineLink>,
        generation: u64,
        folders: Vec<PathBuf>,
    ) {
        let (inner, link) = (Arc::downgrade(self), Arc::clone(link));
        self.spawn(async move {
            let (daemon, icons) = {
                let state = link.state();
                if state.generation != generation {
                    return;
                }
                let Some(daemon) = state.daemon.clone() else {
                    return;
                };
                (daemon, Arc::clone(&state.icons))
            };
            let Some(host) = daemon.host() else { return };
            let style = PathStyle::remote(daemon.info().paths());
            let scratch = FolderMaker::new(Root::Scratch, host.clone(), style);
            let (read, scratch) = futures::join!(icons.repos(host, &folders), scratch.find_root());
            let Some(inner) = inner.upgrade() else { return };
            let mut machines = lock(&inner.machines);
            // Not for a machine removed or replaced meanwhile.
            if machines.on_connection(&link, generation) {
                if let Ok(Some(root)) = scratch {
                    machines.sessions.set_scratch_root(&link.id, root);
                }
                if let Ok(read) = read {
                    machines.sessions.learn(&link.id, &folders, &read);
                }
                machines.emit_list();
            }
        });
    }

    /// Records what open session `session` of `link` says of itself in its
    /// row ([`Machines::feed`]), and sends the list if that changed it.
    fn feed(&self, link: &Arc<MachineLink>, session: &str) {
        let mut machines = lock(&self.machines);
        if machines.serves(link) && machines.feed(link, session) {
            machines.emit_list();
        }
    }

    /// Forgets what `sessions` of `link` said of themselves, once nothing
    /// follows them: their rows show what the daemon's jobs say again.
    fn unfeed<'a>(&self, link: &Arc<MachineLink>, sessions: impl IntoIterator<Item = &'a str>) {
        let mut machines = lock(&self.machines);
        if !machines.serves(link) {
            return;
        }
        for session in sessions {
            machines.sessions.forget_live(&link.id, session);
        }
        machines.emit_list();
    }
}

/// Whether a send is its first try or one after the connection cut off.
/// A retry waits for the session's attach on the new connection first.
#[derive(Clone, Copy, PartialEq, Eq)]
enum SendAttempt {
    First,
    Retry,
}

/// What one try of a prompt or steer came to: sent to its daemon, or
/// refused before it went, which a reconnect doesn't change.
enum SendOutcome<T> {
    Sent(T),
    Refused(ClientError),
}

/// Whether the session is followed, so letting it go ends the send and a
/// retry waits for its attach. One not followed is only tried once, as a
/// steer of a session no screen shows is: nothing local owns it whose end
/// could cancel a retry.
#[derive(Clone, Copy, PartialEq, Eq)]
enum SendSession {
    Followed(u64),
    Loose,
}

/// Whose session an open one is, as rho-ui's desktop tells a session's
/// view from a subagent's (`session_view.rs` `Role`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Role {
    /// One the person started or opened, or another started for them.
    Own,
    /// A subagent's, which its run writes: observed until the person
    /// writes to it.
    Subagent,
}

/// Who writes an open session, and so how the client follows it, as
/// rho-ui's desktop follows a subagent's session
/// (`session_view/subagent.rs` `Writer`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Writer {
    /// The person: attached. Any session but a subagent's, and a
    /// subagent's once the person's prompt attached it.
    Person,
    /// A subagent's run: observed, as it can't be attached to while its
    /// run writes it. It takes nothing then, as the desktop's composer
    /// doesn't (`takes_messages`).
    Run,
    /// No one: its run ended, which ended its observe. What it showed is
    /// all there is, until a prompt attaches it.
    Ended,
    /// The person, whose prompt waits for the attach that makes it theirs
    /// ([`MachineLink::join`]): `requested` once a connection asked for
    /// that attach, and `waiting` while the prompt does.
    Joining { requested: bool, waiting: bool },
}

impl Writer {
    /// How the client follows the session on a connection; `None` once
    /// its observe ended, as the desktop follows it no more then
    /// (`follows_again`).
    fn follow(self) -> Option<Follow> {
        match self {
            Self::Person | Self::Joining { .. } => Some(Follow::Attach),
            Self::Run => Some(Follow::Observe),
            Self::Ended => None,
        }
    }

    /// Whether the client only observes the session: it holds nothing, so
    /// it sends nothing to it, as the desktop's `holds` has it.
    fn observes(self) -> bool {
        matches!(self, Self::Run | Self::Ended)
    }
}

/// Why a subagent's session takes nothing while its run writes it.
const RUN_WRITES: &str = "the subagent's run is writing this session";

/// How the client asks a daemon to follow a session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Follow {
    /// [`Daemon::attach`]: the client takes part in it.
    Attach,
    /// [`Daemon::observe`]: the client watches what its run writes.
    Observe,
}

/// A session a new connection follows again: its ID, where its events
/// left off, and how ([`MachineLink::connected`]).
pub(crate) type Refollow = (String, Option<Cursor>, (u64, Follow));

/// An attach can outlive both its connection and the screen that asked for it.
#[derive(Clone, Copy)]
struct Attachment {
    generation: u64,
    serial: u64,
}

/// Takes back a join ([`MachineLink::join`]) that no connection asked
/// the daemon for yet, as the prompt it was for ends, sent or not: the
/// session is observed again, from its next connection, as rho-ui's
/// desktop takes back a follow-up (`subagent.rs` `withdraw_follow_up`,
/// `unjoin`). An attach a connection asked for settles it by its answer,
/// but isn't asked again for no prompt once its connection closed.
struct Unjoin {
    link: Arc<MachineLink>,
    serial: u64,
    session: String,
}

impl Drop for Unjoin {
    fn drop(&mut self) {
        let mut state = self.link.state();
        if let Some((events, open)) = state
            .session(&self.session)
            .filter(|(_, open)| open.serial == self.serial)
        {
            match &mut open.writer {
                Writer::Joining {
                    requested: false, ..
                } => set_writer(events, &self.link.id, &self.session, open, Writer::Run),
                Writer::Joining { waiting, .. } => *waiting = false,
                _ => return,
            }
            drop(state);
            self.link.touch();
        }
    }
}

/// One logical daemon write held across the requests that make it, as a
/// session start's open, attach and first prompt. While it is held,
/// [`Client::suspend`] counts it as on its way, so that operation can finish
/// before the connection closes. Dropping it ends it.
#[derive(uniffi::Object)]
pub struct WriteLease {
    generation: u64,
    link: Arc<MachineLink>,
}

impl fmt::Debug for WriteLease {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WriteLease").finish_non_exhaustive()
    }
}

impl Drop for WriteLease {
    fn drop(&mut self) {
        let mut state = self.link.state();
        state.in_flight = state.in_flight.saturating_sub(1);
        self.link.touch();
    }
}

/// One machine: how to reach it, and what its connection knows.
pub(crate) struct MachineLink {
    id: String,
    /// Which pairing of this ID this link serves: a call started for an
    /// old pairing can never write through its replacement.
    pairing: u64,
    pub(crate) target: DaemonTarget,
    commands: mpsc::UnboundedSender<Command>,
    pub(crate) retry: Notify,
    task: Mutex<Option<JoinHandle<()>>>,
    /// Lists the machine's saved sessions again, through its connection's
    /// follow loop ([`session_list::follow`]), which alone reads them.
    relist: session_list::Relist,
    /// How many pull-request events each session has sent on this link,
    /// so a list answer asked before one doesn't replace it.
    pull_request_events: Mutex<HashMap<SessionId, u64>>,
    state: Mutex<LinkState>,
    /// Bumped whenever what a send or a suspend waits on changes.
    changes: watch::Sender<u64>,
    /// Held by the file read under way ([`Client::image`]).
    reads: AsyncMutex<()>,
    /// Bound icon reads and decoding independently of transcript pictures.
    icon_reads: AsyncMutex<()>,
    terminals: Mutex<Vec<Arc<terminal::Terminal>>>,
    /// Orders this machine's push writes. One whose answer another depends
    /// on, as removal's unregister depends on a registration under way,
    /// can't pass it on a daemon that runs one connection's requests
    /// concurrently.
    push_writes: Arc<AsyncMutex<PushOwnership>>,
    predecessors: Vec<watch::Receiver<()>>,
}

/// A reusable v1 token requires an acknowledged registration. A redeemed
/// device is ours, but even then only an attempted write needs cleanup.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, uniffi::Record)]
pub struct PushOwnership {
    /// The token came from redeeming a one-time code, not a reusable paste.
    pub redeemed: bool,
    /// An attempted registration on a redeemed token, or a confirmed one.
    pub cleanup_due: bool,
}

/// What a machine's connection knows, whose events go out under its lock.
struct LinkState {
    events: Events,
    /// The machine was removed: a connection task still finishing its
    /// last step tells the app nothing, and keeps no daemon.
    gone: bool,
    connection: Option<ConnectionState>,
    /// Counts the connections that got through, so an attach answered as
    /// one ended doesn't pass for the next.
    generation: u64,
    daemon: Option<Daemon>,
    icons: Arc<icons::Icons>,
    sessions: BTreeMap<String, Open>,
    /// The sessions the app left last, latest first: at most [`Left::KEPT`].
    left: VecDeque<(String, Left)>,
    /// Only while not followed. An open session owns its drafts across reconnects.
    drafts: HashMap<String, Drafts>,
    next_follow: u64,
    /// What the machine lists that names its sessions' handoffs. Empty
    /// until a session with one is open ([`MachineLink::read_models`]).
    listed: Arc<Listed>,
    /// The connection with a list request in flight.
    listed_on: Option<u64>,
    models_ready: Option<u64>,
    probe: Option<(u64, settings::Probe)>,
    /// A subscription ended without a recovery action. Its absence is not
    /// permission for a loose write. Only a new replay can lift the block.
    detached: HashSet<String>,
    /// A suspend is waiting for the writes under way before closing. Until
    /// that close is ordered, a write already due may still start, so one
    /// logical operation spanning requests can finish.
    suspending: bool,
    /// The close a suspend ordered is on its way to the connection's loop.
    /// A resume before then leaves a connection still up alone.
    suspend_close_sent: bool,
    /// How many logical daemon writes a suspend still lets finish. One
    /// network write counts until its answer; a lease can count one logical
    /// write across the requests that make it.
    in_flight: usize,
}

impl LinkState {
    fn new(events: Events) -> Self {
        Self {
            events,
            gone: false,
            connection: None,
            generation: 0,
            daemon: None,
            icons: Arc::default(),
            sessions: BTreeMap::new(),
            left: VecDeque::new(),
            drafts: HashMap::new(),
            next_follow: 0,
            listed: Arc::default(),
            listed_on: None,
            models_ready: None,
            probe: None,
            detached: HashSet::new(),
            suspending: false,
            suspend_close_sent: false,
            in_flight: 0,
        }
    }

    fn current(&self, session: &str, attachment: Attachment) -> bool {
        self.generation == attachment.generation
            && self.daemon.is_some()
            && self
                .sessions
                .get(session)
                .is_some_and(|open| open.serial == attachment.serial)
    }

    fn writable(&self, session: &str) -> Result<SendSession, ClientError> {
        if self.detached.contains(session) {
            return Err(ClientError::NotAttached {
                session: session.to_owned(),
            });
        }
        Ok(self
            .sessions
            .get(session)
            .map_or(SendSession::Loose, |open| {
                SendSession::Followed(open.serial)
            }))
    }

    /// Opens `session` to follow whenever the machine connects, as `role`
    /// says, and returns the connection open now, if one is. One already
    /// followed stays as it is: its attach, or its next connection's,
    /// follows it. Not on a machine removed meanwhile, which tells the app
    /// nothing more. One left a while ago goes on from where its events left
    /// off.
    fn follow(
        &mut self,
        machine: &str,
        session: &str,
        role: Role,
    ) -> Result<Option<(Daemon, Attachment, Option<Cursor>)>, ClientError> {
        if self.gone {
            return Err(ClientError::UnknownMachine {
                machine: machine.to_owned(),
            });
        }
        if self.sessions.contains_key(session) {
            return Ok(None);
        }
        self.next_follow += 1;
        let mut open = Open::new(session, role, self.next_follow, Arc::clone(&self.listed));
        let drafts = self.drafts.remove(session);
        if let Some(at) = self.left.iter().position(|(id, _)| id == session) {
            let (_, left) = self.left.remove(at).expect("just found");
            open.session = left.session;
            open.transcript = left.transcript;
            open.surfaces = left.surfaces;
            open.workspace = left.workspace;
            open.cursor = open.reattach();
            open.kept = true;
        } else if let Some(drafts) = drafts {
            open.surfaces.restore(drafts);
        }
        let cursor = open.cursor.clone();
        self.sessions.insert(session.to_owned(), open);
        Ok(self.daemon.clone().map(|daemon| {
            (
                daemon,
                Attachment {
                    generation: self.generation,
                    serial: self.next_follow,
                },
                cursor,
            )
        }))
    }

    /// The folder `session` works in, once it was attached.
    fn workspace(&self, session: &str) -> Option<&PathBuf> {
        if let Some(open) = self.sessions.get(session) {
            return open.workspace.as_ref();
        }
        let (_, left) = self.left.iter().find(|(id, _)| id == session)?;
        left.workspace.as_ref()
    }

    /// What `session` says, followed now or left lately.
    fn read(&self, session: &str) -> Option<(&Transcript, &Session)> {
        if let Some(open) = self.sessions.get(session) {
            return Some((&open.transcript, &open.session));
        }
        let (_, left) = self.left.iter().find(|(id, _)| id == session)?;
        Some((&left.transcript, &left.session))
    }

    /// Open `session`, with where its events go, which may be sent only
    /// while this is held.
    fn session(&mut self, session: &str) -> Option<(&Events, &mut Open)> {
        let open = self.sessions.get_mut(session)?;
        Some((&self.events, open))
    }

    /// [`Self::session`], or that it isn't followed.
    fn followed(&mut self, session: &str) -> Result<(&Events, &mut Open), ClientError> {
        self.session(session)
            .ok_or_else(|| ClientError::NotAttached {
                session: session.to_owned(),
            })
    }

    fn open(&mut self, session: &str) -> Result<&mut Open, ClientError> {
        self.sessions
            .get_mut(session)
            .ok_or_else(|| ClientError::NotAttached {
                session: session.to_owned(),
            })
    }
}

impl MachineLink {
    fn state(&self) -> MutexGuard<'_, LinkState> {
        lock(&self.state)
    }

    async fn restore_after_reconnect(
        &self,
        session: &str,
        queued: &rho_ui_core::TurnId,
        generation: u64,
        changes: &mut watch::Receiver<u64>,
    ) -> bool {
        loop {
            {
                let state = self.state();
                if state.gone {
                    return false;
                }
                if let Some(open) = state.sessions.get(session).filter(|open| {
                    state.generation != generation
                        && state.daemon.is_some()
                        && !state.suspend_close_sent
                        && open.attached_on == Some(state.generation)
                        && open.caught_up()
                }) {
                    let current = &open.session;
                    // A different turn, even with identical words, proves nothing.
                    return !current.queue().messages.iter().any(|m| &m.turn == queued)
                        && !current.took_queued(queued);
                }
            }
            if changes.changed().await.is_err() {
                return false;
            }
        }
    }

    /// Wakes what waits on this machine's connection, sessions, or sends.
    fn touch(&self) {
        self.changes.send_modify(|change| *change += 1);
    }

    /// Takes the connection up now for a send to `session`, and counts the
    /// send until its guard drops. Waits while the machine connects or the
    /// app is suspended.
    async fn send_ready(
        self: &Arc<Self>,
        machine: &str,
        session: &str,
        followed: SendSession,
        changes: &mut watch::Receiver<u64>,
    ) -> Result<(Daemon, WriteLease), ClientError> {
        loop {
            {
                let mut state = self.state();
                if state.gone {
                    return Err(ClientError::UnknownMachine {
                        machine: machine.to_owned(),
                    });
                }
                let generation = state.generation;
                let not_attached = || ClientError::NotAttached {
                    session: session.to_owned(),
                };
                let current = state.writable(session)?;
                if followed != SendSession::Loose && current != followed {
                    return Err(not_attached());
                }
                let waiting_for_attach = match (followed, state.sessions.get_mut(session)) {
                    (SendSession::Loose, _) => false,
                    (SendSession::Followed(_), None) => return Err(not_attached()),
                    (SendSession::Followed(_), Some(open))
                        if open.attach_failed_on == Some(generation) =>
                    {
                        return Err(not_attached());
                    }
                    // Observed, it takes nothing; once the attach its prompt
                    // asked for was refused, the prompt fails with why.
                    (SendSession::Followed(_), Some(open)) if open.writer.observes() => {
                        return Err(match (&open.join_refused, open.writer) {
                            (Some(refused), _) => refused.clone(),
                            (None, Writer::Run) => ClientError::Busy {
                                message: RUN_WRITES.to_owned(),
                            },
                            (None, _) => not_attached(),
                        });
                    }
                    (SendSession::Followed(_), Some(open)) => {
                        // As rho-ui's desktop: a send goes once the
                        // session's attach on this connection answered, so
                        // its daemon has it loaded.
                        open.writer != Writer::Person || open.attached_on != Some(generation)
                    }
                };
                if !state.suspend_close_sent {
                    if let Some(daemon) = state.daemon.clone() {
                        if !waiting_for_attach {
                            state.in_flight += 1;
                            self.touch();
                            return Ok((
                                daemon,
                                WriteLease {
                                    generation,
                                    link: Arc::clone(self),
                                },
                            ));
                        }
                    } else if matches!(state.connection, Some(ConnectionState::Failed { .. })) {
                        return Err(ClientError::NotConnected {
                            machine: machine.to_owned(),
                        });
                    }
                }
            }
            if changes.changed().await.is_err() {
                return Err(ClientError::Closed);
            }
        }
    }

    /// Returns once `session` is no longer followed, as after
    /// [`Client::detach`].
    async fn session_gone(
        &self,
        session: &str,
        followed: SendSession,
        changes: &mut watch::Receiver<u64>,
    ) {
        loop {
            if self.state().writable(session).ok() != Some(followed) {
                return;
            }
            if changes.changed().await.is_err() {
                return;
            }
        }
    }

    /// Makes the person the writer of `session`, a subagent's whose run
    /// ended, before a prompt to it, as rho-ui's desktop follows a subagent
    /// up (`subagent.rs` `follow_up`): the attach goes now if the machine
    /// is connected, else with its next connection, and the prompt waits
    /// for it. Refused, as while its parent follows it up, it is observed
    /// again ([`Self::reattach`]). One whose observe has caught up with
    /// no turn running may have ended just now, before the daemon said:
    /// it is tried too. Nothing for any other session: one a run writes
    /// takes no prompt ([`Self::send_ready`]).
    /// Hold the guard it returns, for a join, across the prompt: a prompt
    /// that ends before any connection asked for the attach takes the join
    /// back.
    ///
    /// # Errors
    ///
    /// [`ClientError::Unsupported`] for a subagent whose runtime isn't rho's,
    /// which rho can't continue.
    fn join(
        self: &Arc<Self>,
        inner: &Arc<Inner>,
        session: &str,
        followed: SendSession,
    ) -> Result<Option<Unjoin>, ClientError> {
        let SendSession::Followed(serial) = followed else {
            return Ok(None);
        };
        let attach = {
            let mut state = self.state();
            if state.writable(session)? != followed {
                return Err(ClientError::NotAttached {
                    session: session.to_owned(),
                });
            }
            let (generation, daemon) = (state.generation, state.daemon.clone());
            let Some((events, open)) = state.session(session) else {
                return Ok(None);
            };
            let ended = match open.writer {
                Writer::Ended => true,
                // Never while its observe is unanswered, whose answer
                // would land on the attach's replay.
                Writer::Run => {
                    open.attached_on == Some(generation)
                        && open.caught_up()
                        && !open.session.state().is_busy()
                }
                Writer::Person | Writer::Joining { .. } => false,
            };
            if !ended {
                return Ok(None);
            }
            if !open.continues {
                return Err(ClientError::Unsupported {
                    message: "only rho continues a subagent's session".to_owned(),
                });
            }
            open.join_refused = None;
            let joining = Writer::Joining {
                requested: daemon.is_some(),
                waiting: true,
            };
            set_writer(events, &self.id, session, open, joining);
            open.attached_on = None;
            open.attach_failed_on = None;
            let cursor = open.reattach();
            daemon.map(|daemon| {
                (
                    daemon,
                    Attachment {
                        generation,
                        serial: open.serial,
                    },
                    cursor,
                )
            })
        };
        self.touch();
        if let Some((daemon, generation, cursor)) = attach {
            let (link, shared) = (Arc::clone(self), Arc::clone(inner));
            let session = session.to_owned();
            // Its own task, so a prompt given up doesn't leave the attach
            // half done.
            inner.spawn(async move {
                (link.reattach(
                    &shared,
                    &daemon,
                    generation,
                    &session,
                    cursor,
                    Follow::Attach,
                ))
                .await;
            });
        }
        Ok(Some(Unjoin {
            serial,
            link: Arc::clone(self),
            session: session.to_owned(),
        }))
    }

    /// Sends one request until its daemon answers, it fails, or a followed
    /// `session` is let go. A followed try the connection cuts off goes again
    /// on the next one, once the session's attach there has answered. A loose
    /// send, to a session nothing here follows, isn't retried: nothing local
    /// owns it whose end could cancel it.
    async fn send_with_retry<T, F, Fut>(
        self: &Arc<Self>,
        machine: &str,
        session: &str,
        followed: SendSession,
        mut request: F,
    ) -> Result<T, ClientError>
    where
        F: FnMut(Daemon) -> Fut,
        Fut: Future<Output = Result<T, DaemonError>>,
    {
        let mut changes = self.changes.subscribe();
        let mut attempt = SendAttempt::First;
        loop {
            let (daemon, guard) = match self
                .send_ready(machine, session, followed, &mut changes)
                .await
            {
                Ok(ready) => ready,
                Err(ClientError::NotConnected { .. }) if attempt == SendAttempt::Retry => {
                    return Err(ClientError::Closed);
                }
                Err(error) => return Err(error),
            };
            let result = if followed == SendSession::Loose {
                request(daemon).await
            } else {
                let gone = self.session_gone(session, followed, &mut changes);
                tokio::select! {
                    biased;
                    () = gone => {
                        drop(guard);
                        return Err(ClientError::NotAttached {
                            session: session.to_owned(),
                        });
                    }
                    result = request(daemon) => result,
                }
            };
            drop(guard);
            if followed != SendSession::Loose && self.state().writable(session)? != followed {
                return Err(ClientError::NotAttached {
                    session: session.to_owned(),
                });
            }
            match result {
                Ok(done) => return Ok(done),
                Err(DaemonError::Closed | DaemonError::Stopping(_)) => {
                    if followed == SendSession::Loose {
                        return Err(ClientError::Closed);
                    }
                    attempt = SendAttempt::Retry;
                }
                Err(error) => return Err(error.into()),
            }
        }
    }

    /// Lets sends start again, and dials the machine now if its connection
    /// is closed or closing. One a suspend had yet to close stays up.
    fn resume_now(&self) {
        let dial = {
            let mut state = self.state();
            state.suspending = false;
            let close_sent = state.suspend_close_sent;
            state.suspend_close_sent = false;
            close_sent
                || matches!(
                    state.connection,
                    Some(ConnectionState::Suspended | ConnectionState::Failed { .. })
                )
        };
        self.touch();
        if dial {
            let _ = self.commands.send(Command::ResumeNow);
        }
    }

    /// Stops new sends for a suspend. Returns false when the machine is
    /// gone.
    fn begin_suspend(&self) -> bool {
        let mut state = self.state();
        if state.gone {
            return false;
        }
        state.suspending = true;
        drop(state);
        self.touch();
        true
    }

    /// Orders the connection closed while the state lock orders it against
    /// a resume. Sending once is enough: more closes change nothing.
    fn close_locked(&self, state: &mut LinkState) {
        if state.suspend_close_sent {
            return;
        }
        state.suspend_close_sent = true;
        let _ = self.commands.send(Command::Suspend);
    }

    /// Orders the connection closed for a suspend, unless a resume already
    /// cancelled it. The order and a resume agree under the state lock.
    fn close_for_suspend(&self) {
        let mut state = self.state();
        if state.gone || !state.suspending {
            return;
        }
        self.close_locked(&mut state);
    }

    /// Closes the connection now, with whatever is on its way. Its sends go
    /// again once the app resumes.
    fn suspend_now(&self) {
        if self.begin_suspend() {
            self.close_for_suspend();
        }
    }

    /// Waits for the sends on their way to be acked, then closes the
    /// connection and returns once it is closed. Returns early when the app
    /// resumes first. `begin_suspend` has already marked the hold; this
    /// future may first run only after a quick resume, so it doesn't start
    /// one itself.
    async fn suspend(self: &Arc<Self>) {
        let mut changes = self.changes.subscribe();
        loop {
            let closing = {
                let mut state = self.state();
                if state.gone || !state.suspending {
                    return;
                }
                if state.in_flight == 0 {
                    self.close_locked(&mut state);
                }
                state.suspend_close_sent
            };
            if closing {
                break;
            }
            if changes.changed().await.is_err() {
                return;
            }
        }
        loop {
            {
                let state = self.state();
                if state.gone
                    || !state.suspending
                    || matches!(state.connection, Some(ConnectionState::Suspended))
                {
                    return;
                }
            }
            if changes.changed().await.is_err() {
                return;
            }
        }
    }

    /// Changes open `session` with `change`, tells the app what that
    /// changed, and records what it says of itself in its row
    /// ([`Inner::feed`]). Nothing for a session not open.
    fn change_open(self: &Arc<Self>, inner: &Inner, session: &str, change: impl FnOnce(&mut Open)) {
        self.apply_change(inner, session, self.state(), change);
    }

    fn apply_change(
        self: &Arc<Self>,
        inner: &Inner,
        session: &str,
        mut state: MutexGuard<'_, LinkState>,
        change: impl FnOnce(&mut Open),
    ) {
        let generation = state.generation;
        let daemon = state.daemon.clone();
        let Some((events, open)) = state.session(session) else {
            return;
        };
        change(open);
        let fresh =
            open.resume.is_some() && open.attached_on == Some(generation) && open.caught_up();
        note_changes(events, &self.id, session, open);
        let changed = open.caught_up() && open.live_changed();
        if let (Some(daemon), Some(write)) = (daemon, open.release_switch()) {
            self.configure(
                inner,
                session,
                Attachment {
                    generation,
                    serial: open.serial,
                },
                daemon,
                write,
            );
            open.notify_settings(events, &self.id, session);
        }
        let need_models = open.transcript.handed_off() || fresh;
        if fresh {
            state.detached.remove(session);
            self.touch();
        }
        drop(state);
        if changed {
            inner.feed(self, session);
        }
        if need_models {
            self.read_models(inner, settings::ModelRead::List);
        }
    }

    /// Stops following `session`, and tells the app why with `reason` if
    /// it was open: its row shows what the daemon's jobs say again.
    fn close(
        self: &Arc<Self>,
        inner: &Inner,
        session: &str,
        reason: Option<DetachReason>,
        expected: Option<Attachment>,
    ) -> bool {
        let mut state = self.state();
        if expected.is_some_and(|a| !state.current(session, a)) {
            return false;
        }
        let Some(mut open) = state.sessions.remove(session) else {
            return false;
        };
        let drafts = open.surfaces.drafts();
        if !drafts.is_empty() {
            state.drafts.insert(session.to_owned(), drafts);
        }
        if reason.is_none() && expected.is_none() && open.attached_on == Some(state.generation) {
            if let Some(daemon) = &state.daemon {
                open.leave(daemon);
            }
        }
        if let Some(reason) = reason {
            if matches!(reason, DetachReason::Failed { .. }) {
                state.detached.insert(session.to_owned());
            }
            state.events.send(ClientEvent::SessionDetached {
                machine: self.id.clone(),
                session: session.to_owned(),
                reason,
            });
        } else if expected.is_none() && open.readable() {
            state
                .left
                .push_front((session.to_owned(), Left::from(open)));
            state.left.truncate(Left::KEPT);
        }
        drop(state);
        self.touch();
        inner.unfeed(self, [session]);
        true
    }

    /// Records whether rho continues open `session`, as `sessions`, the
    /// list, read it, and tells the app what that changes of what it can
    /// send. Under the machines lock, as the lock order has it.
    fn read_continues(&self, sessions: &Sessions, session: &str) {
        let continues = sessions.continues(&self.id, session);
        let mut state = self.state();
        if let Some((events, open)) = state.session(session) {
            if open.continues != continues {
                open.continues = continues;
                note_composing(events, &self.id, session, open);
            }
        }
    }

    /// Has the machine, once removed, tell the app nothing more: a
    /// connection task still finishing its last step, or an attach
    /// answered meanwhile, finds it gone.
    fn silence(&self) {
        let mut state = self.state();
        state.gone = true;
        state.icons.clear();
        state.sessions.clear();
        state.left.clear();
        state.drafts.clear();
        drop(state);
        self.touch();
    }

    /// Ends a silenced machine's connection task and closes its connection.
    fn retire(&self) {
        if let Some(task) = lock(&self.task).take() {
            task.abort();
        }
        let daemon = self.state().daemon.take();
        if let Some(daemon) = daemon {
            daemon.close();
        }
    }

    /// Ends a replaced machine's connection task, but keeps its connection
    /// open only long enough for a push write already under way to finish.
    /// The same credential must not unregister, and a reusable token must
    /// not claim ownership the reply never confirmed. The wait uses the
    /// first-connect transport budget: a stalled answer can't keep the old
    /// link open, which closes either way.
    fn retire_completing_push(self: &Arc<Self>, inner: &Inner, done: watch::Sender<()>) {
        if let Some(task) = lock(&self.task).take() {
            task.abort();
        }
        if let Some(daemon) = self.state().daemon.take() {
            let link = Arc::clone(self);
            let budget = lock(&inner.timing).first_connect;
            inner.spawn(async move {
                let complete = async {
                    let _push_order = link.push_write_order().await;
                };
                let _ = tokio::time::timeout(budget, complete).await;
                daemon.close();
                drop(done);
            });
        }
    }

    /// Ends a removed or replaced machine's connection task, but keeps its
    /// connection open only for its own bounded best-effort unregister. The
    /// write holds the connection object itself, so re-pairing the machine's
    /// ID can't make it unregister the replacement, and the push order keeps
    /// it behind a registration already under way on that pairing. The wait
    /// for that write and the unregister share the first-connect transport
    /// budget: a stalled answer can't keep the old link open, which closes
    /// either way.
    fn retire_unregistering_push(self: &Arc<Self>, inner: &Inner, done: watch::Sender<()>) {
        if let Some(task) = lock(&self.task).take() {
            task.abort();
        }
        if let Some(daemon) = self.state().daemon.take() {
            let link = Arc::clone(self);
            let budget = lock(&inner.timing).first_connect;
            inner.spawn(async move {
                let unregister = async {
                    let push_order = link.push_write_order().await;
                    if push_order.cleanup_due {
                        let _ = daemon.unregister_push().await;
                    }
                };
                let _ = tokio::time::timeout(budget, unregister).await;
                daemon.close();
                drop(done);
            });
        }
    }

    /// The turn to write this machine's push registration. rho's daemon
    /// runs concurrent requests concurrently, so only an answered earlier
    /// write orders a later one after it.
    pub(crate) async fn push_write_order(&self) -> tokio::sync::MutexGuard<'_, PushOwnership> {
        for mut done in self.predecessors.iter().cloned() {
            // Retirement drops its sender after closing the old connection.
            let _ = done.changed().await;
        }
        self.push_writes.lock().await
    }

    fn daemon(&self, id: &str) -> Result<Daemon, ClientError> {
        self.state()
            .daemon
            .clone()
            .ok_or_else(|| ClientError::NotConnected {
                machine: id.to_owned(),
            })
    }

    /// Takes the connection for one write the core doesn't resend, counted
    /// until its guard drops so `suspend` waits for it. A suspend whose
    /// close is already ordered starts no more.
    pub(crate) fn daemon_for_write(
        self: &Arc<Self>,
        id: &str,
    ) -> Result<(Daemon, WriteLease), ClientError> {
        let mut state = self.state();
        if state.gone {
            return Err(ClientError::UnknownMachine {
                machine: id.to_owned(),
            });
        }
        if state.suspend_close_sent {
            return Err(ClientError::NotConnected {
                machine: id.to_owned(),
            });
        }
        let daemon = state
            .daemon
            .clone()
            .ok_or_else(|| ClientError::NotConnected {
                machine: id.to_owned(),
            })?;
        state.in_flight += 1;
        self.touch();
        Ok((
            daemon,
            WriteLease {
                generation: state.generation,
                link: Arc::clone(self),
            },
        ))
    }

    pub(crate) fn set_state(&self, state: ConnectionState) {
        let mut held = self.state();
        self.set_connection(&mut held, state);
    }

    fn set_connection(&self, held: &mut LinkState, state: ConnectionState) {
        if held.gone || held.connection.as_ref() == Some(&state) {
            return;
        }
        held.connection = Some(state.clone());
        held.events.send(ClientEvent::Connection {
            machine: self.id.clone(),
            pairing: self.pairing,
            state,
        });
        self.touch();
    }

    /// Takes `daemon` as the connection, says it is connected, and returns
    /// the sessions to follow again, each with its cursor and how, for
    /// [`Self::resync`]: those open now, but for one whose observe ended.
    /// One lock does all, so a session the app attaches meanwhile is
    /// either here or attached by the app on this connection, never both.
    pub(crate) fn connected(&self, daemon: Daemon) -> (Vec<Refollow>, u64) {
        let mut state = self.state();
        if state.gone {
            daemon.close();
            return (Vec::new(), state.generation);
        }
        state.generation += 1;
        state.icons = Arc::new(state.icons.reconnect());
        let generation = state.generation;
        state.daemon = Some(daemon);
        self.set_connection(&mut state, ConnectionState::Connected);
        self.touch();
        let open = state
            .sessions
            .iter_mut()
            .filter_map(|(id, open)| {
                if let Writer::Joining { requested, .. } = &mut open.writer {
                    *requested = true;
                }
                let how = open.writer.follow()?;
                Some((id.clone(), open.cursor.clone(), (open.serial, how)))
            })
            .collect();
        (open, generation)
    }

    /// The connection ended: each open session holds its events until it
    /// is attached again.
    pub(crate) fn disconnected(self: &Arc<Self>, inner: &Inner) {
        let open: Vec<String> = {
            let mut state = self.state();
            state.daemon = None;
            let LinkState {
                events, sessions, ..
            } = &mut *state;
            for (id, open) in sessions.iter_mut() {
                open.settings.disconnected();
                open.cursor = open.reattach();
                open.reported = None;
                open.attached_on = None;
                // A join's attach went with the connection: the next asks
                // for it again if its prompt still waits, else observes the
                // session.
                match &mut open.writer {
                    Writer::Joining {
                        waiting: true,
                        requested,
                    } => *requested = false,
                    Writer::Joining { waiting: false, .. } => {
                        set_writer(events, &self.id, id, open, Writer::Run);
                    }
                    _ => {}
                }
            }
            state.sessions.keys().cloned().collect()
        };
        self.touch();
        // What they said is stale until they are followed again, and what
        // the connection read of pull requests went with it.
        {
            let mut machines = lock(&inner.machines);
            if machines.serves(self) {
                machines
                    .entries
                    .get_mut(&self.id)
                    .expect("current link")
                    .list_state = None;
                machines.sessions.disconnected(&self.id);
                let forgot = machines.bots.forget(&self.id);
                if forgot {
                    let snapshot = machines.bots.snapshot();
                    machines
                        .events
                        .send(ClientEvent::BotsChanged { bots: snapshot });
                    let Machines { sessions, bots, .. } = &mut *machines;
                    sessions.sync_bots(bots);
                }
                machines.emit_list();
            }
        }
        inner.unfeed(self, open.iter().map(String::as_str));
    }

    /// A connection that got through: the open sessions follow again, each
    /// from its cursor, then the session list is read afresh and followed.
    /// The attaches are sent first, so their replays come before the
    /// list's answer.
    pub(crate) async fn resync(
        inner: Arc<Inner>,
        machine: Arc<Self>,
        daemon: Daemon,
        open: Vec<Refollow>,
        generation: u64,
    ) {
        // As rho-ui's desktop does on each connection: which daemon it is,
        // as its hello names it, and its folders asked about again, as an
        // upgraded daemon may read them now.
        let identity = daemon.info().identity();
        {
            let mut machines = lock(&inner.machines);
            if !machines.on_connection(&machine, generation) {
                return;
            }
            if let Some(entry) = machines.entries.get_mut(&machine.id) {
                entry.daemon_id = identity.map(|id| id.id.clone());
            }
            if let Some(identity) = identity {
                machines
                    .known_daemons
                    .insert(machine.id.clone(), identity.id.clone());
            }
            machines.sessions.connected(&machine.id, identity);
            if machines
                .bots
                .connected(&machine.id, generation, daemon.info())
            {
                let snapshot = machines.bots.snapshot();
                machines
                    .events
                    .send(ClientEvent::BotsChanged { bots: snapshot });
                let Machines { sessions, bots, .. } = &mut *machines;
                sessions.sync_bots(bots);
            }
            machines.emit_list();
            machines.joins.notify_all();
        }
        let attaches = open.into_iter().map(|(id, cursor, how)| {
            let (inner, machine, daemon) = (&inner, &machine, &daemon);
            let (serial, how) = how;
            async move {
                machine
                    .reattach(
                        inner,
                        daemon,
                        Attachment { generation, serial },
                        &id,
                        cursor,
                        how,
                    )
                    .await;
            }
        });
        let bot_read = async {
            if daemon.info().keeps_bot() {
                let result = daemon.bot().await;
                let mut machines = lock(&inner.machines);
                if machines.on_connection(&machine, generation)
                    && machines.bots.read(&machine.id, generation, result)
                {
                    machines.emit_bots();
                }
            }
        };
        futures::future::join3(
            futures::future::join_all(attaches),
            bot_read,
            session_list::follow(
                &daemon,
                &machine.relist,
                &machine.pull_request_events,
                |read| inner.list_read(&machine, generation, read),
                |mut list| {
                    let mut machines = lock(&inner.machines);
                    if !machines.on_connection(&machine, generation) {
                        return;
                    }
                    let events = lock(&machine.pull_request_events);
                    list.sets.retain(|(session, _)| {
                        list.asked.get(session).copied().unwrap_or(0)
                            == events.get(session).copied().unwrap_or(0)
                    });
                    drop(events);
                    machines
                        .sessions
                        .read_pull_requests(&machine.id.as_str().into(), list);
                    machines.emit_list();
                },
            ),
        )
        .await;
    }

    /// Follows `session` as `how` says, from `cursor` if it has one. The
    /// attach a send asked for makes the person its writer.
    async fn attach(
        self: &Arc<Self>,
        inner: &Inner,
        daemon: &Daemon,
        attachment: Attachment,
        session: &str,
        cursor: Option<Cursor>,
        how: Follow,
    ) -> Result<(), ClientError> {
        if !self.state().current(session, attachment) {
            return Ok(());
        }
        let id = SessionId::from(session);
        let attached = match how {
            Follow::Attach => daemon.attach(&id, cursor.as_ref()).await,
            Follow::Observe => daemon.observe(&id, cursor.as_ref()).await,
        };
        let mut state = self.state();
        if !state.current(session, attachment) {
            return Ok(());
        }
        let attached = attached?;
        let elapsed = attached.turn_elapsed();
        let Some((events, open)) = state.session(session) else {
            return Ok(());
        };
        open.attached_on = Some(attachment.generation);
        open.attach_failed_on = None;
        if how == Follow::Attach && matches!(open.writer, Writer::Joining { .. }) {
            set_writer(events, &self.id, session, open, Writer::Person);
        }
        self.apply_change(inner, session, state, |open| {
            // An attach can beat the connection's first roster update.
            if !daemon.info().keeps_bot() {
                open.transcript.set_chat(None);
            }
            open.transcript.note_workspace(attached.workspace());
            open.workspace = Some(attached.workspace().to_path_buf());
            let continuity = open.session.attached(attached);
            if matches!(continuity, Continuity::Replaced { kept: 0, .. }) {
                open.surfaces.replaced();
            }
            open.resume = Some(match continuity {
                _ if open.resume == Some(Resume::Rewind) => Resume::Rewind,
                Continuity::Replaced { kept: 0, .. } => Resume::Rewind,
                Continuity::Kept if cursor.is_some() => Resume::Tail,
                // First attach or replay from the last saved entry.
                Continuity::Kept | Continuity::Replaced { .. } => Resume::Reset,
            });
            open.transcript
                .attached(elapsed, TurnInstant::now(), continuity);
        });
        self.touch();
        Ok(())
    }

    /// Follows `session`, trying a refusal once more, as the app did
    /// before the core followed sessions itself.
    async fn attach_retried(
        self: &Arc<Self>,
        inner: &Inner,
        daemon: &Daemon,
        attachment: Attachment,
        session: &str,
        cursor: Option<Cursor>,
        how: Follow,
    ) -> Result<(), ClientError> {
        let mut first = self
            .attach(inner, daemon, attachment, session, cursor.clone(), how)
            .await;
        if matches!(
            first,
            Err(ClientError::Daemon { .. } | ClientError::Busy { .. })
        ) {
            first = self
                .attach(inner, daemon, attachment, session, cursor, how)
                .await;
        }
        first
    }

    /// Follows an open `session` again as `how` says, from `cursor`, as the
    /// app asked before. One that fails stays wanted, as it did in the app,
    /// and the next connection tries it again; the app is told why. One
    /// whose connection closed first is attached again by the next. A
    /// subagent's session the person wrote, or whose prompt asked for the
    /// attach ([`Self::join`]), refused, as while its parent follows it
    /// up, is observed again instead, as rho-ui's desktop does
    /// (`subagent.rs` `joined`), and a prompt waiting fails with why.
    async fn reattach(
        self: &Arc<Self>,
        inner: &Inner,
        daemon: &Daemon,
        attachment: Attachment,
        session: &str,
        mut cursor: Option<Cursor>,
        mut how: Follow,
    ) {
        // Twice at most: an observe refused isn't tried again here.
        loop {
            let Err(error) = self
                .attach_retried(inner, daemon, attachment, session, cursor, how)
                .await
            else {
                return;
            };
            let observe = {
                let mut state = self.state();
                if !state.current(session, attachment) {
                    return;
                }
                let Some((events, open)) = state.session(session) else {
                    return;
                };
                // The connection's end settles a join's attach
                // ([`Self::disconnected`]).
                if error == ClientError::Closed {
                    return;
                }
                if how == Follow::Attach && open.role == Role::Subagent {
                    open.join_refused = Some(error.clone());
                    set_writer(events, &self.id, session, open, Writer::Run);
                    Some(open.reattach())
                } else {
                    open.attach_failed_on = Some(attachment.generation);
                    None
                }
            };
            let Some(observed_from) = observe else {
                self.report_detach(
                    attachment,
                    session,
                    DetachReason::Failed {
                        message: error.to_string(),
                    },
                );
                return;
            };
            // The prompt waiting for the attach fails now.
            self.touch();
            (cursor, how) = (observed_from, Follow::Observe);
        }
    }

    /// The picker and handoff rows share a list per connection. A runtime
    /// with models listed on demand gets one refresh when the picker opens.
    fn read_models(self: &Arc<Self>, inner: &Inner, read: settings::ModelRead) {
        let refresh = read == settings::ModelRead::Refresh;
        let (daemon, generation) = {
            let mut state = self.state();
            if state.listed_on == Some(state.generation)
                || (read == settings::ModelRead::List
                    && state.models_ready == Some(state.generation))
            {
                return;
            }
            if refresh {
                if state.probe.is_some_and(|(on, _)| on == state.generation)
                    || state.models_ready != Some(state.generation)
                {
                    return;
                }
                state.probe = Some((state.generation, settings::Probe::Asking));
            }
            let Some(daemon) = state.daemon.clone() else {
                return;
            };
            state.listed_on = Some(state.generation);
            (daemon, state.generation)
        };
        let link = Arc::clone(self);
        inner.spawn(async move {
            if refresh {
                let _ = daemon.refresh_models().await;
            }
            let read = Listed::read(&daemon).await;
            let mut state = link.state();
            if state.generation != generation {
                return;
            }
            state.listed_on = None;
            if refresh {
                state.probe = Some((generation, settings::Probe::Asked));
            }
            if let Ok(read) = read {
                state.listed = Arc::new(read);
                state.models_ready = Some(generation);
            } else if !refresh {
                return;
            }
            let LinkState {
                events,
                sessions,
                listed,
                ..
            } = &mut *state;
            for (id, open) in sessions.iter_mut() {
                open.listed = Arc::clone(listed);
                open.notify_settings(events, &link.id, id);
                note_changes(events, &link.id, id, open);
            }
        });
    }

    /// Tells the app `session` couldn't attach, while keeping it wanted for
    /// the next connection.
    fn report_detach(&self, attachment: Attachment, session: &str, reason: DetachReason) {
        let reported = {
            let state = self.state();
            if state.current(session, attachment) {
                state.events.send(ClientEvent::SessionDetached {
                    machine: self.id.clone(),
                    session: session.to_owned(),
                    reason,
                });
                true
            } else {
                false
            }
        };
        if reported {
            self.touch();
        }
    }

    /// Routes one of the daemon's events to the session it is for.
    pub(crate) fn route(self: &Arc<Self>, inner: &Arc<Inner>, daemon: &Daemon, event: DaemonEvent) {
        match event {
            DaemonEvent::Update { session, update } => {
                // Its mark changed: the machine's sessions are listed again,
                // as rho-ui's desktop does, as whoever marked it may have
                // marked the sessions it started, which nothing here
                // follows.
                if update.mark_changed().is_some() {
                    self.relist.now.notify_one();
                }
                // `Session::apply` holds no pull requests, so what this
                // says of them replaces the list's own, as rho-ui's
                // desktop does, before the session itself is changed.
                if let Some(pull_requests) = update.pull_requests() {
                    // Before the event itself is taken, so a list answer
                    // asked before it never replaces it.
                    *lock(&self.pull_request_events)
                        .entry(SessionId::from(session.as_str()))
                        .or_default() += 1;
                    let key = session_key(&self.id, session.as_str());
                    let set = pull_requests.clone();
                    let mut machines = lock(&inner.machines);
                    if machines.serves(self) {
                        machines.sessions.replace_pull_requests(&key, set);
                        machines.emit_list();
                    }
                }
                self.change_open(inner, session.as_str(), |open| {
                    let was_busy = open.session.state().is_busy();
                    let held = open.session.queue().held;
                    let empty = open.session.queue().messages.is_empty();
                    if let Some(index) = open.session.apply(update) {
                        open.transcript.touch(index);
                    }
                    if was_busy != open.session.state().is_busy()
                        || held != open.session.queue().held
                        || empty != open.session.queue().messages.is_empty()
                    {
                        self.touch();
                    }
                });
            }
            DaemonEvent::Detached { session, reason } => match reason {
                Detached::Behind => {
                    let (cursor, generation, how) = {
                        let mut state = self.state();
                        let generation = state.generation;
                        let Some(open) = state.sessions.get_mut(session.as_str()) else {
                            return;
                        };
                        let Some(how) = open.writer.follow() else {
                            return;
                        };
                        (
                            open.reattach(),
                            Attachment {
                                generation,
                                serial: open.serial,
                            },
                            how,
                        )
                    };
                    let (machine, daemon) = (Arc::clone(self), daemon.clone());
                    let shared = Arc::clone(inner);
                    inner.spawn(async move {
                        let id = session.as_str();
                        (machine.reattach(&shared, &daemon, generation, id, cursor, how)).await;
                    });
                }
                Detached::Unknown => {
                    self.close(
                        inner,
                        session.as_str(),
                        Some(DetachReason::Failed {
                            message: "Rho stopped sending updates for this session.".to_owned(),
                        }),
                        None,
                    );
                }
                Detached::Deleted => {
                    self.close(inner, session.as_str(), Some(DetachReason::Deleted), None);
                }
                // Only an observer hears it, once nothing writes the
                // session: a subagent's run ended. Not followed again, as
                // the desktop has it (`SessionView::unload`), until a
                // prompt attaches it.
                Detached::Unloaded => {
                    let mut state = self.state();
                    if let Some((events, open)) = (state.session(session.as_str()))
                        .filter(|(_, open)| open.writer == Writer::Run)
                    {
                        open.join_refused = None;
                        set_writer(events, &self.id, session.as_str(), open, Writer::Ended);
                    }
                }
                // The connection closes next, and a redial attaches it
                // again.
                Detached::Restarting | Detached::Stopping => {}
            },
            DaemonEvent::BotChanged(state) => {
                let generation = self.state().generation;
                let mut machines = lock(&inner.machines);
                if machines.on_connection(self, generation)
                    && machines.bots.changed(&self.id, generation, state)
                {
                    machines.emit_bots();
                }
            }
            // Those of a machine linked with it, which its jobs don't say.
            DaemonEvent::SessionsChanged => self.relist.changed.send_modify(|said| *said += 1),
            // Not the phone's: settings, logins, and the link's state,
            // which the connection's loop reads itself.
            _ => {}
        }
    }
}

/// Tells the app what changed in open `session` of `machine`, once an
/// attach's replay caught up: its surfaces, its whole timeline after the
/// attach, then the rows and turns that changed, its turn's state, and its
/// requests.
/// Under the machine's state lock, which holds `open`.
fn note_changes(events: &Events, machine: &str, session: &str, open: &mut Open) {
    if !open.caught_up() {
        return;
    }
    // Before the rows that draw them, which then show at their height.
    open.surfaces.sync(&mut open.session);
    note_surfaces(events, machine, session, open);
    let now = TurnInstant::now();
    open.transcript.name_models(&open.session, &open.listed);
    let changed = open.transcript.sync(&mut open.session, now);
    open.waiting_since = match (open.session.waits_on_person(), open.waiting_since) {
        (false, _) => None,
        (true, since) => Some(since.unwrap_or(now)),
    };
    let state = open.transcript.state(&open.session);
    if let Some(resume) = open.resume.take() {
        open.loading = Weak::new();
        open.transcript.replayed(&open.session);
        let composing = open.composing();
        let timeline = (open.transcript).whole(
            &open.session,
            open.inputs(),
            state.clone(),
            composing.clone(),
        );
        open.shown_state = Some(state);
        open.settings_changed();
        open.shown_composing = Some(composing);
        open.shown_inputs = timeline.inputs.iter().map(|input| input.id).collect();
        events.send(ClientEvent::TimelineReplaced {
            machine: machine.to_owned(),
            session: session.to_owned(),
            resume,
            timeline,
        });
        open.transcript.shown_replay();
        return;
    }
    note_composing(events, machine, session, open);
    if let Some(changed) = changed {
        events.send(ClientEvent::TimelineChanged {
            machine: machine.to_owned(),
            session: session.to_owned(),
            change: open.transcript.change(&open.session, changed),
        });
        open.transcript.shown_replay();
    }
    if open.shown_state.as_ref() != Some(&state) {
        open.shown_state = Some(state.clone());
        events.send(ClientEvent::TurnChanged {
            machine: machine.to_owned(),
            session: session.to_owned(),
            state,
        });
    }
    let inputs = open.inputs();
    let open_now: BTreeSet<u64> = inputs.iter().map(|input| input.id).collect();
    for input in inputs {
        if !open.shown_inputs.contains(&input.id) {
            events.send(ClientEvent::InputAsked {
                machine: machine.to_owned(),
                session: session.to_owned(),
                input,
            });
        }
    }
    for gone in open.shown_inputs.difference(&open_now) {
        events.send(ClientEvent::InputResolved {
            machine: machine.to_owned(),
            session: session.to_owned(),
            input: *gone,
        });
    }
    open.shown_inputs = open_now;
}

/// Tells the app of open `session`'s surfaces that changed since it was last
/// told, and returns them. Under the machine's state lock, which holds
/// `open`.
fn note_surfaces(events: &Events, machine: &str, session: &str, open: &mut Open) -> Vec<Surface> {
    let changed = open.surfaces.take_changed();
    for surface in &changed {
        events.send(ClientEvent::SurfaceChanged {
            machine: machine.to_owned(),
            session: session.to_owned(),
            surface: surface.clone(),
        });
    }
    changed
}

/// Makes `writer` the writer of open `session` of `machine`, and tells the
/// app what that changes of what the person can send it. Every change of
/// who writes it goes through here; set `join_refused` first, which the
/// app reads as `kept`. Under the machine's state lock, which holds
/// `open`.
fn set_writer(events: &Events, machine: &str, session: &str, open: &mut Open, writer: Writer) {
    open.writer = writer;
    note_composing(events, machine, session, open);
}

/// Tells the app what the person can send open `session` of `machine`,
/// and who runs it, if that changed since its timeline said: as its
/// writer changes ([`set_writer`]), its own events, once caught up, change
/// who runs it, or a read of the session list says whether rho continues
/// it. Under the machine's state lock, which holds `open`.
fn note_composing(events: &Events, machine: &str, session: &str, open: &mut Open) {
    let changed = open.settings_changed();
    let Some(shown) = &open.shown_composing else {
        return;
    };
    let composing = open.composing();
    if !changed && *shown == composing {
        return;
    }
    open.shown_composing = Some(composing.clone());
    events.send(ClientEvent::ComposingChanged {
        machine: machine.to_owned(),
        session: session.to_owned(),
        composing,
    });
}

/// A session the app no longer follows, for when it comes back: its timeline
/// can show at once, and the daemon then sends only what came since.
struct Left {
    session: Session,
    transcript: Transcript,
    surfaces: Surfaces,
    workspace: Option<PathBuf>,
}

impl Left {
    /// How many sessions are kept; the one left longest ago goes first. It
    /// bounds the memory they take: a replay opens each with 64 KiB of its
    /// history, and reading back and pictures in its messages add to that.
    const KEPT: usize = 8;
}

impl From<Open> for Left {
    fn from(open: Open) -> Self {
        let mut transcript = open.transcript;
        // Their senders wait for an answer that this follow won't hear.
        transcript.reactions = reactions::Sending::default();
        Self {
            session: open.session,
            transcript,
            surfaces: open.surfaces,
            workspace: open.workspace,
        }
    }
}

/// A session the app follows.
struct Open {
    /// Distinguishes a fresh follow of the same session on the same connection.
    serial: u64,
    session: Session,
    /// Its machine's [`LinkState::listed`].
    listed: Arc<Listed>,
    /// Its rows and turns.
    transcript: Transcript,
    /// What its `ui` calls showed.
    surfaces: Surfaces,
    loading: Weak<()>,
    /// Where its events left off when the connection ended.
    cursor: Option<Cursor>,
    /// Set by an attach's answer until the replay caught up, which shows
    /// the whole timeline, with what the daemon sent again.
    resume: Option<Resume>,
    /// It goes on from a [`Left`], whose timeline the app still shows.
    kept: bool,
    /// What the app was last told.
    shown_state: Option<TurnState>,
    shown_inputs: BTreeSet<u64>,
    /// Since when it has waited on a person, while it does.
    waiting_since: Option<TurnInstant>,
    /// What its row was last told of it ([`Machines::feed`]): `Some` just
    /// while the session list holds it, from this connection; none until
    /// its replay caught up, before it is listed, and once its connection
    /// ended ([`MachineLink::disconnected`]).
    reported: Option<Live>,
    /// The folder it works in, once attached: a message's pictures are
    /// read from it.
    workspace: Option<PathBuf>,
    /// The connection its attach, or observe, answered on, if it is this
    /// one. A send cut off goes again once its attach has, as rho-ui's
    /// desktop sends then.
    attached_on: Option<u64>,
    /// The connection its reattach refused, if it is this one. The
    /// session stays wanted for the next connection, but a send waiting
    /// here fails rather than waiting on an attach that already failed.
    attach_failed_on: Option<u64>,
    /// Whose it is, as the session list said when the app followed it.
    role: Role,
    /// Who writes it, and so whether it is attached or observed.
    writer: Writer,
    /// Why the attach a send asked for was refused, for that send
    /// ([`MachineLink::join`]).
    join_refused: Option<ClientError>,
    /// Whether rho continues it, a subagent's whose run ended, as the
    /// session list last read its row ([`Sessions::continues`]).
    continues: bool,
    /// What the app was last told it can send ([`note_composing`]), once
    /// its timeline told it.
    shown_composing: Option<Composing>,
    settings: settings::Settings,
}

impl Open {
    fn reattach(&mut self) -> Option<Cursor> {
        self.session.reattach(self.surfaces.retained())
    }

    fn new(session: &str, role: Role, serial: u64, listed: Arc<Listed>) -> Self {
        Self {
            serial,
            listed,
            role,
            writer: match role {
                Role::Own => Writer::Person,
                Role::Subagent => Writer::Run,
            },
            join_refused: None,
            continues: false,
            shown_composing: None,
            kept: false,
            settings: settings::Settings::default(),
            session: Session::new(SessionId::from(session)),
            transcript: Transcript::new(),
            surfaces: Surfaces::default(),
            loading: Weak::new(),
            cursor: None,
            resume: None,
            shown_state: None,
            shown_inputs: BTreeSet::new(),
            waiting_since: None,
            reported: None,
            workspace: None,
            attached_on: None,
            attach_failed_on: None,
        }
    }

    /// Whether what the app shows of it can be read here: it was told a
    /// timeline, and no replay is writing that one again.
    fn readable(&self) -> bool {
        (self.kept || self.shown_composing.is_some())
            && !matches!(self.resume, Some(Resume::Rewind | Resume::Reset))
    }

    /// Whether an attach's replay caught up: until then what changes is
    /// history, not what it does now.
    fn caught_up(&self) -> bool {
        !self.session.is_replaying()
    }

    /// Whether what it says of itself differs from what its row was told.
    fn live_changed(&self) -> bool {
        self.reported.as_ref() != Some(&self.live())
    }

    /// What it says of itself, for its row in the session list.
    // rho-ui-core: what an open session's row shows is rho-ui's
    // (`session_view.rs` `SessionView::live`, `activity`), restated here;
    // a session with no title yet keeps the saved list's, where rho-ui's
    // shows its first prompt.
    fn live(&self) -> Live {
        let session = &self.session;
        let activity = match (self.waiting_since, self.transcript.running_since()) {
            _ if matches!(session.state(), RunState::NotRestored(_)) => Activity::Lost,
            (Some(since), _) => Activity::Waiting(Some(since)),
            (None, _) if !session.inputs().is_empty() => Activity::Asking,
            // The daemon's jobs say where it waits.
            (None, Some(_)) if session.delay() == Some(Delay::Queued) => Activity::Queued(None),
            (None, Some(since)) => Activity::Working(Some(since)),
            (None, None) if session.waits_on_background() => Activity::Background,
            (None, None) => Activity::Idle,
        };
        Live {
            title: session.title().map(Arc::from),
            activity,
            kind: session.agent().map(Kind::of),
            // None until the session's options arrive, which isn't empty.
            added_dirs: session.options().map(|_| session.added_dirs().to_vec()),
            runtime: session.engine().runtime(),
        }
    }

    /// What the person can send it, and who runs it, as rho-ui's desktop
    /// shows a subagent's session (`subagent.rs` `takes_messages`,
    /// `render_subagent_status`).
    // rho-ui-core: what rho-ui's line says of who runs it is rho-ui's
    // (`session_settings.rs` `model_summary`), restated as data: a runtime
    // that sets its own reasoning shows none.
    fn composing(&self) -> Composing {
        let session = &self.session;
        let options = session.options();
        let reasoning = options.and_then(|options| options.reasoning()).filter(|_| {
            session
                .engine()
                .unavailable(Capability::ModelSettings)
                .is_none()
        });
        let continuable = self.continues;
        let queue = session.queue();
        let own = || queue.messages.iter().filter(|m| m.editable());
        Composing {
            handing_off: !session.state().is_busy() && session.running_handoff().is_some(),
            waiting: own().filter(|m| m.steer).map(|m| m.text.clone()).collect(),
            queued: own().find(|m| !m.steer).map(|next| {
                let status =
                    queue
                        .problem
                        .as_deref()
                        .unwrap_or(if queue.held { "Held" } else { "Queued" });
                format!("{status} ({}): {}", own().count(), next.text)
            }),
            writer: match self.writer {
                Writer::Person | Writer::Joining { .. } => SessionWriter::Person,
                Writer::Run => SessionWriter::Run {
                    continuable,
                    kept: matches!(self.join_refused, Some(ClientError::Busy { .. })),
                },
                Writer::Ended => SessionWriter::Ended { continuable },
            },
            agent: session.agent().map(str::to_owned),
            model: (options.and_then(|options| options.model().current_choice()))
                .map(|choice| choice.label().to_owned()),
            reasoning: reasoning.map(|reasoning| reasoning.current().label().to_owned()),
            context: session.usage().map(|usage| ContextUse {
                used: usage.used(),
                size: usage.size(),
            }),
        }
    }

    fn inputs(&self) -> Vec<InputPrompt> {
        self.session.inputs().iter().map(InputPrompt::of).collect()
    }

    /// The open request the daemon numbered `id`. Found by reading each
    /// open request's id, not by making a `rho_ui_core::InputId` of `id`: the app
    /// may only answer what the session has open.
    fn request(&self, id: u64) -> Option<&rho_ui_core::InputRequest> {
        self.session
            .inputs()
            .iter()
            .find(|request| request.id().as_u64() == id)
    }

    /// The timeline as the app was last told it.
    fn timeline(&self) -> SessionTimeline {
        let state = self.shown_state.clone().unwrap_or(TurnState::Idle);
        let composing = (self.shown_composing.clone()).unwrap_or_else(|| self.composing());
        (self.transcript).whole(&self.session, self.inputs(), state, composing)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn timeline(client: &Client, id: &str) {
        loop {
            if matches!(client.next_event().await,
                ClientEvent::TimelineReplaced { session, .. } if session == id)
            {
                return;
            }
        }
    }

    async fn rejects_writes(client: &Client, fake: &crate::FakeMachine) {
        let sent = client
            .prompt("devbox", "work", "stale", vec![], &PromptKey::new())
            .await;
        assert_eq!(
            fake.prompts("work"),
            0,
            "a detached prompt reached the daemon: {sent:?}"
        );
        assert!(matches!(sent, Err(ClientError::NotAttached { .. })));
        assert!(matches!(
            client
                .steer("devbox", "work", "stale", vec![], &PromptKey::new(), None)
                .await,
            Err(ClientError::NotAttached { .. })
        ));
        assert!(matches!(
            client.stop("devbox", "work", None).await,
            Err(ClientError::NotAttached { .. })
        ));
        assert!(matches!(
            client
                .answer(
                    "devbox",
                    "work",
                    1,
                    InputReply::Questions {
                        answers: HashMap::new()
                    }
                )
                .await,
            Err(ClientError::NotAttached { .. })
        ));
    }

    /// Neither acquiring nor dropping a previous prompt's join may take
    /// the next follow-up away from the person while it waits offline.
    #[test]
    fn a_reopened_subagent_owns_its_own_join() {
        let fake = crate::FakeMachine::start();
        let client = Client::new();
        client
            .connect(&fake.machine("devbox".to_owned()))
            .expect("a valid machine");
        client.begin_suspend();
        smol::block_on(client.suspend());
        let link = client.inner.machine("devbox").expect("the machine");
        let observe_ended = || {
            let mut state = link.state();
            state
                .follow("devbox", "sub", Role::Subagent)
                .expect("follow offline");
            let open = state.open("sub").expect("observed");
            open.continues = true;
            open.writer = Writer::Ended;
            state.writable("sub").expect("current follow")
        };
        let old = observe_ended();
        let first = link.join(&client.inner, "sub", old).expect("first prompt");
        smol::block_on(client.detach("devbox", "sub")).expect("leave sub");
        let current = observe_ended();
        assert!(matches!(
            link.join(&client.inner, "sub", old),
            Err(ClientError::NotAttached { .. })
        ));
        let _second = link
            .join(&client.inner, "sub", current)
            .expect("second prompt");
        drop(first);
        let timeline = client.timeline("devbox", "sub").expect("still followed");
        assert!(matches!(timeline.composing.writer, SessionWriter::Person));
    }

    #[test]
    fn an_unknown_detach_blocks_writes_until_a_fresh_follow() {
        let fake = crate::FakeMachine::start();
        fake.save_session("work", "Work");
        fake.save_session("other", "Other");
        let client = Client::new();
        client
            .connect(&fake.machine("devbox".to_owned()))
            .expect("a valid machine");
        smol::block_on(smol::future::or(
            async {
                client.attach("devbox", "work").await.expect("follow work");
                timeline(&client, "work").await;
                let link = client.inner.machine("devbox").expect("the machine");
                let daemon = client.daemon("devbox").expect("connected");
                let old = link.state().writable("work").expect("following");
                let old_attach = {
                    let state = link.state();
                    Attachment {
                        generation: state.generation,
                        serial: state.sessions["work"].serial,
                    }
                };
                link.route(
                    &client.inner,
                    &daemon,
                    DaemonEvent::Detached {
                        session: SessionId::from("work"),
                        reason: Detached::Unknown,
                    },
                );
                loop {
                    if let ClientEvent::SessionDetached {
                        machine,
                        session,
                        reason,
                    } = client.next_event().await
                    {
                        assert_eq!(machine, "devbox");
                        assert_eq!(session, "work");
                        assert!(
                            matches!(reason, DetachReason::Failed { message } if !message.is_empty())
                        );
                        break;
                    }
                }
                assert!(matches!(
                    client.timeline("devbox", "work"),
                    Err(ClientError::NotAttached { .. })
                ));
                client
                    .prompt("devbox", "other", "loose", vec![], &PromptKey::new())
                    .await
                    .expect("a loose prompt");
                client
                    .attach("devbox", "other")
                    .await
                    .expect("another subscription");
                timeline(&client, "other").await;
                rejects_writes(&client, &fake).await;

                // The synthetic detach only reached the client, not the fake daemon.
                client.detach("devbox", "work").await.expect("leave work");
                assert!(matches!(
                    client.stop("devbox", "work", None).await,
                    Err(ClientError::NotAttached { .. })
                ));
                client
                    .attach("devbox", "work")
                    .await
                    .expect("follow afresh");
                timeline(&client, "work").await;
                // An old attach refusal must not close the replacement.
                assert!(!link.close(&client.inner, "work", None, Some(old_attach)));
                let delayed: Result<(), ClientError> = link
                    .send_with_retry("devbox", "work", old, |_| async {
                        panic!("an old request reached the new subscription")
                    })
                    .await;
                assert!(matches!(delayed, Err(ClientError::NotAttached { .. })));
                client
                    .prompt("devbox", "work", "fresh", vec![], &PromptKey::new())
                    .await
                    .expect("a fresh prompt");
                assert_eq!(fake.prompts("work"), 1);
            },
            async {
                smol::Timer::after(Duration::from_secs(10)).await;
                panic!("the client did not settle the subscription");
            },
        ));
    }
}
