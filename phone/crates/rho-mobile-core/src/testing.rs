//! A machine for the app's own tests: rho-ui-core's fake daemon behind its
//! fake bridge, in the app's process, so an XCTest in the Simulator can
//! drive the real [`crate::Client`] through the Swift bindings, or in the
//! UI tests' runner, beside the app it drives. Only a `test-support` build
//! has it, which the app never ships.

use std::{path::PathBuf, sync::Mutex};

use rho_ui_core::{
    fake_bridge::FakeBridge,
    fake_daemon::{
        Answers, BotMethods, Delivered, DeviceMethods, FakeDaemon, MeshMethods, NextHandoff, Pose,
        Recording, RuntimeMethods, Script, SessionLists, Started, StreamPart, LEAD_CARDS,
    },
    AwayReason, LinkState, Origin, SessionId, VouchSetting,
};

use crate::{client::Machine, lock};

/// The picture [`FakeMachine::save_pictures_session`] puts in a session's
/// folder: a white square on blue, 640 x 320.
const PLOT: &[u8] = include_bytes!("testing/plot.png");

/// The token the fake bridge takes: any well-formed one.
const TOKEN: &str = "rho_daemon_0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a";

/// rho-ui-core's fake daemon behind its fake bridge on 127.0.0.1, set up
/// as `rho daemon bridge setup` sets one up, so the daemon pairs, lists
/// and revokes the devices whose tokens the bridge takes: the token it
/// starts with is device `rho-ui`. It runs until dropped.
#[derive(Debug, uniffi::Object)]
pub struct FakeMachine {
    bridge: FakeBridge,
    daemon: FakeDaemon,
    /// Holds the machine's home and rho home, where a lead's folder is
    /// made; `root` is its path, symlinks resolved, as the daemon names
    /// what it makes.
    _homes: tempfile::TempDir,
    root: PathBuf,
    /// The folders of the pictured sessions it saved, removed with it.
    folders: Mutex<Vec<tempfile::TempDir>>,
}

#[uniffi::export]
impl FakeMachine {
    /// Starts one, with the fake daemon's saved sessions.
    ///
    /// # Panics
    ///
    /// If the OS refuses a temporary directory, a socket or a thread.
    #[uniffi::constructor]
    pub fn start() -> Self {
        Self::with(Script::default())
    }

    /// Starts one with bot support enabled (`BotMethods::Served`).
    ///
    /// # Panics
    ///
    /// If the OS refuses a temporary directory, a socket or a thread.
    #[uniffi::constructor]
    pub fn start_with_bot() -> Self {
        Self::with(Script {
            bot: BotMethods::Served,
            ..Script::default()
        })
    }

    /// Starts one as rho 3.43, where a lead that switches runtime stays a
    /// lead and a session on Claude Code can switch back.
    ///
    /// # Panics
    ///
    /// If the OS refuses a temporary directory, a socket or a thread.
    #[uniffi::constructor]
    pub fn start_switching_leads() -> Self {
        Self::with(Script {
            runtimes: RuntimeMethods::SwitchesLeads,
            ..Script::default()
        })
    }

    /// Holds `session`'s next switch while its summary is written, until a
    /// stop cancels it.
    pub fn hold_model_switch(&self, session: &str) {
        self.daemon
            .script_handoff(&SessionId::from(session), NextHandoff::Holds);
    }

    /// A windowed session titled History with sixty saved turns.
    ///
    /// # Panics
    ///
    /// If the OS refuses a temporary directory, a socket or a thread.
    #[uniffi::constructor]
    pub fn start_history() -> Self {
        let machine = Self::with(Script {
            replay_turns: 60,
            ..Script::default()
        });
        machine.daemon.retitle("old", "History");
        machine
    }

    /// Holds the saved-session snapshot without holding the handshake.
    pub fn hold_session_lists(&self) {
        self.daemon.hold(Answers::SessionLists);
    }

    /// Whether the daemon has a snapshot waiting to be delivered.
    pub fn session_lists_waiting(&self) -> bool {
        self.daemon.waiting(Answers::SessionLists) > 0
    }

    /// Delivers held snapshots and resumes ordinary listing.
    pub fn release_session_lists(&self) {
        self.daemon.release(Answers::SessionLists);
    }

    /// Holds page answers, but not live events.
    pub fn hold_history(&self) {
        self.daemon.hold(Answers::HistoryPages);
    }

    /// Whether the reader has requested a page whose answer is held.
    pub fn history_waiting(&self) -> bool {
        self.daemon.waiting(Answers::HistoryPages) > 0
    }

    /// Releases held answers and serves subsequent pages normally.
    pub fn release_history(&self) {
        self.daemon.release(Answers::HistoryPages);
    }

    /// Starts one as a daemon from before session marks, which refuses
    /// them.
    ///
    /// # Panics
    ///
    /// If the OS refuses a temporary directory, a socket or a thread.
    #[uniffi::constructor]
    pub fn start_before_marks() -> Self {
        Self::with(Script {
            session_lists: SessionLists::Plain,
            ..Script::default()
        })
    }

    /// Starts one as a machine where push isn't set up: the daemon serves
    /// paired devices but its hello doesn't name push.
    ///
    /// # Panics
    ///
    /// If the OS refuses a temporary directory, a socket or a thread.
    #[uniffi::constructor]
    pub fn start_without_push() -> Self {
        Self::with(Script {
            devices: DeviceMethods::NoPush,
            ..Script::default()
        })
    }

    /// Starts one that supports join-once pairing and names itself `name`.
    ///
    /// # Panics
    ///
    /// If the OS refuses a temporary directory, a socket or a thread.
    #[uniffi::constructor]
    pub fn start_join_once(name: &str) -> Self {
        let machine = Self::with(Script {
            mesh: MeshMethods::JoinOnce,
            ..Script::default()
        });
        machine.daemon.name_machine(name);
        machine
    }

    /// Links this machine with `other` both ways.
    pub fn link_with(&self, other: &Self) {
        self.daemon.link_with(&other.daemon);
    }

    /// Marks `other` as asleep on this machine's links.
    pub fn set_link_asleep(&self, other: &Self) {
        self.daemon.set_link(
            &other.daemon,
            &LinkState::Asleep {
                since: 1,
                reason: AwayReason::Sleep,
            },
            None,
        );
    }

    /// Marks `other` as online on this machine's links.
    pub fn set_link_online(&self, other: &Self) {
        self.daemon.set_link(
            &other.daemon,
            &LinkState::Online {
                since: 2,
                rtt_ms: None,
            },
            None,
        );
    }

    /// Configures this machine to refuse vouched pairings.
    pub fn set_vouch_refuse(&self) {
        self.daemon.set_vouch_setting(VouchSetting::Refuse);
    }

    /// Saves session `id`, titled `title`, in a folder of its own that
    /// holds `plot.png`, the picture the prompt "pictures" names, and not
    /// `missing.png`, the other one it names.
    ///
    /// # Panics
    ///
    /// If the OS refuses a temporary directory, or the picture in it.
    pub fn save_pictures_session(&self, id: &str, title: &str) {
        let folder = tempfile::tempdir().expect("a temporary directory");
        std::fs::write(folder.path().join("plot.png"), PLOT).expect("the picture is written");
        self.daemon.save_session(id, folder.path(), title);
        lock(&self.folders).push(folder);
    }

    /// The machine to hand [`crate::Client::connect`], named `id`.
    pub fn machine(&self, id: String) -> Machine {
        Machine {
            id,
            address: self.bridge.address().to_string(),
            token: TOKEN.to_owned(),
        }
    }

    /// How many prompts started a turn in session `session`.
    pub fn prompts(&self, session: &str) -> u64 {
        u64::try_from(self.daemon.prompts(session)).unwrap_or(u64::MAX)
    }

    /// The text of each steer session `session` received, oldest first.
    pub fn steer_texts(&self, session: &str) -> Vec<String> {
        self.daemon
            .steers(session)
            .iter()
            .map(|steer| steer.text().to_owned())
            .collect()
    }

    /// The folder session `session` works in, a worktree's for one in a
    /// new worktree; `None` if the daemon has no such session.
    pub fn cwd(&self, session: &str) -> Option<String> {
        let cwd = self.daemon.cwd(session)?;
        Some(cwd.to_string_lossy().into_owned())
    }

    /// The agent session `session` runs as, such as `lead`; `None` if the
    /// daemon has no such session.
    pub fn agent(&self, session: &str) -> Option<String> {
        self.daemon.agent(session)
    }

    /// The machine's rho home, which holds the leads' folders.
    pub fn rho_home(&self) -> String {
        self.root.join("rho").to_string_lossy().into_owned()
    }

    /// How many clients follow session `session` now: one that closed its
    /// connection, as the app does in the background, no longer does.
    pub fn followers(&self, session: &str) -> u64 {
        u64::try_from(self.daemon.followers(session)).unwrap_or(u64::MAX)
    }

    /// How many times a client attached to session `session`.
    pub fn attaches(&self, session: &str) -> u64 {
        u64::try_from(self.daemon.attaches(session)).unwrap_or(u64::MAX)
    }

    /// How many times a client following session `session` again got only
    /// the events after its cursor in the daemon's stream
    /// ([`crate::Resume::Tail`]), not the session replayed.
    pub fn tails(&self, session: &str) -> u64 {
        u64::try_from(self.daemon.tails(session)).unwrap_or(u64::MAX)
    }

    /// Runs a turn of the daemon's own in idle session `session`, as when
    /// background work it waited on finished: a card, a read, and the reply
    /// `reply`.
    ///
    /// # Panics
    ///
    /// If the daemon has no session `session`, or it runs a turn: the test
    /// has a bug.
    pub fn deliver(&self, session: &str, reply: &str) {
        self.daemon.deliver(&SessionId::from(session), reply);
    }

    /// Runs a turn of the daemon's own in idle session `session` that
    /// delivers the user message `origin` wrote, as when another session
    /// prompts it or rho writes one itself, then answers `reply`.
    ///
    /// # Panics
    ///
    /// As [`Self::deliver`].
    pub fn deliver_message(&self, session: &str, origin: Origin, text: &str, reply: &str) {
        self.daemon.deliver_messages(
            &SessionId::from(session),
            &[Delivered::Message(origin, text)],
            reply,
        );
    }

    /// Runs a turn of the daemon's own in idle session `session` that
    /// delivers a report of a session it started, as rho delivers one to a
    /// lead: "w2", "TACO loader", reports it is done (rho-ui-core's
    /// `LEAD_CARDS`). Then the reply `reply`.
    ///
    /// # Panics
    ///
    /// As [`Self::deliver`].
    pub fn deliver_report(&self, session: &str, reply: &str) {
        self.daemon.deliver_messages(
            &SessionId::from(session),
            &[Delivered::Card(&LEAD_CARDS[1])],
            reply,
        );
    }

    /// Declines session `session`'s open request as another client would,
    /// as from the desktop, and the turn goes on.
    ///
    /// # Panics
    ///
    /// If the session has no open request: the test has a bug.
    pub fn decline_elsewhere(&self, session: &str) {
        self.daemon.decline_elsewhere(session);
    }

    /// Saves session `id`, titled `title`, in a project folder of its own,
    /// changed now.
    pub fn save_session(&self, id: &str, title: &str) {
        let folder = std::env::temp_dir().join("projects").join(id);
        self.daemon.save_session(id, &folder, title);
    }

    /// Saves lead `id`, titled `title`, in a folder of its own and given
    /// no project, as a lead the person started on the desktop.
    pub fn save_lead(&self, id: &str, title: &str) {
        let folder = std::env::temp_dir().join("leads").join(id);
        self.daemon.save_lead(id, &folder, title, &[]);
    }

    /// Has session `parent` start session `id`, titled `title` and running
    /// as agent `agent`, such as `orchestrator` or `pr-worker`, as rho's
    /// `sessions` tool does; its first turn ended.
    ///
    /// # Panics
    ///
    /// If the daemon has no session `parent`: the test has a bug.
    pub fn start_session(&self, parent: &str, id: &str, title: &str, agent: &str) {
        self.daemon.start_session(parent, id, title, Started::Idle);
        self.daemon.set_agent(id, agent);
    }

    /// Ends session `parent`'s oldest running subagent, as rho does when
    /// its run answers.
    ///
    /// # Panics
    ///
    /// If the session runs no subagent: the test has a bug.
    pub fn finish_subagent(&self, parent: &str) {
        self.daemon.finish_subagent(&SessionId::from(parent));
    }

    /// Has session `id`'s turn ask the person `question`.
    ///
    /// # Panics
    ///
    /// If the daemon has no session `id`: the test has a bug.
    pub fn ask(&self, id: &str, question: &str) {
        self.daemon.pose(id, Pose::Question(question));
    }

    /// Its version-1 pairing string, on the machine `name`: the token it
    /// takes, as `rho daemon bridge pair` prints it.
    pub fn pairing(&self, name: &str) -> String {
        FakeBridge::pairing(&self.bridge.address().to_string(), TOKEN, name)
    }

    /// A version-2 pairing string, on the machine `name`, with a one-time
    /// code it mints now.
    pub fn pairing_code(&self, name: &str) -> String {
        self.bridge
            .pairing_code(&self.bridge.address().to_string(), name)
    }

    /// Lets every code minted so far and not yet redeemed expire.
    pub fn expire_codes(&self) {
        self.bridge.expire_codes();
    }

    /// Each device that redeemed a code, in order.
    pub fn paired(&self) -> Vec<FakeDevice> {
        self.bridge
            .paired()
            .into_iter()
            .map(|(name, platform)| FakeDevice { name, platform })
            .collect()
    }
}

/// A device that redeemed one of a [`FakeMachine`]'s codes, as it named
/// itself.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct FakeDevice {
    /// The name it gave.
    pub name: String,
    /// The platform it gave, such as `ios`.
    pub platform: Option<String>,
}

/// Points temporary files at `/tmp`. The fake daemon's socket goes under
/// its temporary rho home, and an iOS app's own temporary directory, deep
/// in the Simulator's device folder, makes a socket path longer than Unix
/// allows (104 bytes). The Simulator shares the Mac's `/tmp`; a device has
/// none, but the fake never runs on one.
fn short_temp_dir() {
    let tmp = PathBuf::from("/tmp");
    if std::env::temp_dir().as_os_str().len() > 40 && tmp.is_dir() {
        let _ = tempfile::env::override_temp_dir(&tmp);
    }
}

impl FakeMachine {
    /// Whether the daemon can read older messages.
    pub fn history_pages(&self, pages: crate::HistoryPages) {
        self.daemon.history_pages(pages);
    }

    /// Let the fake remember started prompts, not just queued messages.
    pub fn retain_prompt_receipts(&self) {
        self.daemon.enable_uploads();
    }

    /// Pause at one stage of a start.
    pub fn hold(&self, stage: Answers) {
        self.daemon.hold(stage);
    }

    /// Whether the request reached the paused stage.
    pub fn waiting(&self, stage: Answers) -> bool {
        self.daemon.waiting(stage) != 0
    }

    /// Continue the paused request on its original connection.
    pub fn release(&self, stage: Answers) {
        self.daemon.release(stage);
    }

    /// Cut the current connection before letting the answer go.
    pub fn lose_answer(&self, stage: Answers) {
        self.bridge.stall();
        self.daemon.release(stage);
    }

    /// A machine whose roster cannot be read.
    pub fn unreadable_bots() -> Self {
        Self::with(Script {
            bot: BotMethods::Refused,
            ..Script::default()
        })
    }

    /// Two unopened private chats and a channel of the second bot.
    pub fn two_bots() -> Self {
        use rho_ui_core::{Bot, BotChannel, BotDiscord, BotFace, BotServer};
        let machine = Self::with(Script {
            bot: BotMethods::Multiple,
            ..Script::default()
        });
        machine
            .daemon
            .add_bot(Bot::new("Willow", BotFace::Cat, None, None));
        let mut discord = BotDiscord::new("app", "owner", "invite");
        let mut channel = BotChannel::new(
            "room",
            "garden",
            BotServer::new("server", "Garden"),
            machine.root.clone(),
        );
        channel.session = Some(rho_ui_core::SessionId::from("garden").into());
        discord.channels.push(channel);
        machine
            .daemon
            .add_bot(Bot::new("Pine", BotFace::Sprout, None, Some(discord)));
        machine
    }

    /// Has the bot post `text` to an idle channel session.
    ///
    /// # Panics
    ///
    /// If `session` does not exist or has a turn in progress.
    pub fn post(&self, session: &str, text: &str) {
        self.daemon.deliver_messages(
            &SessionId::from(session),
            &[Delivered::Post("", text, Ok(()))],
            "",
        );
    }

    /// Has the bot react with `emoji` to the last message of an idle session.
    ///
    /// # Panics
    ///
    /// As [`Self::post`].
    pub fn react(&self, session: &str, emoji: &str) {
        self.daemon.deliver_messages(
            &SessionId::from(session),
            &[Delivered::React(emoji, Ok(()))],
            "",
        );
    }

    /// Starts a turn in idle session `session` with the prompt `text`, for
    /// [`Self::stream`] to answer.
    ///
    /// # Panics
    ///
    /// As [`Self::post`].
    pub fn begin(&self, session: &str, text: &str) {
        self.daemon
            .start_messages(&SessionId::from(session), &[Delivered::Prompt(text)]);
    }

    /// Adds `piece` to the reply of the turn [`Self::begin`] started.
    ///
    /// # Panics
    ///
    /// If no turn runs in `session`.
    pub fn stream(&self, session: &str, piece: &str) {
        self.daemon
            .stream(&SessionId::from(session), StreamPart::Reply(piece));
    }

    /// Ends the turn [`Self::begin`] started, whose whole reply was `reply`.
    ///
    /// # Panics
    ///
    /// As [`Self::stream`].
    pub fn end(&self, session: &str, reply: &str) {
        self.daemon
            .stream(&SessionId::from(session), StreamPart::Done(reply));
    }

    /// Has the followers of `session` read its whole timeline again.
    ///
    /// # Panics
    ///
    /// If the daemon has no session `session`.
    pub fn fall_behind(&self, session: &str) {
        self.daemon.fall_behind(&SessionId::from(session));
    }

    /// Simulate a daemon that predates reactions and replies.
    pub fn without_prompt_about(&self) {
        self.daemon.without_prompt_about();
    }

    /// Leave a permission prompt open while the chat receives messages.
    pub fn ask_approval(&self, session: &str) {
        self.daemon.pose(session, Pose::Approval("build"));
    }

    /// Use the fake bridge's heartbeat clock to simulate a lost receipt.
    ///
    /// # Panics
    /// If the fixture token is invalid.
    pub fn connect_with_clock(&self, client: &crate::Client, id: &str) {
        let target = rho_ui_core::BridgeTarget::with_token(
            self.bridge.address(),
            TOKEN.parse().expect("fixture token"),
        )
        .with_heartbeat_clock(self.bridge.heartbeat_clock());
        client.connect_bridge(id, target);
    }

    /// Allow a new model to be picked before the next turn.
    pub fn defer_model_switch(&self, session: &str) {
        self.daemon
            .hand_off_model_changes(&SessionId::from(session));
    }

    /// Upload with the original filename, as on a current Rho.
    pub fn enable_named_uploads(&self) {
        self.daemon.enable_named_uploads();
    }

    /// Pause file uploads before dispatch.
    pub fn hold_uploads(&self) {
        self.daemon.enable_uploads();
        self.daemon.hold(Answers::Uploads);
    }

    /// Hold a reply after the queue shows the new message.
    pub fn hold_prompt_answers(&self) {
        self.daemon.hold(Answers::PromptAnswers);
    }

    /// Release the replies held after the queue changed.
    pub fn release_prompt_answers(&self) {
        self.daemon.release(Answers::PromptAnswers);
    }

    /// Holds prompts so a test can cut the connection before the reply.
    pub fn hold_prompts(&self) {
        self.daemon.hold(Answers::Prompts);
    }

    /// Whether a prompt has reached the daemon.
    pub fn prompt_waiting(&self) -> bool {
        self.daemon.waiting(Answers::Prompts) != 0
    }

    /// Let the daemon start the held turn but lose its answer on the old socket.
    pub fn lose_prompt_reply(&self) {
        self.bridge.stall();
        self.daemon.release(Answers::Prompts);
    }

    /// Starts one whose fake daemon runs `script`.
    fn with(script: Script) -> Self {
        short_temp_dir();
        Self::serving(FakeDaemon::start(script))
    }

    /// Puts `daemon` behind a bridge, in a home of its own.
    fn serving(daemon: FakeDaemon) -> Self {
        let bridge = FakeBridge::set_up(&daemon, TOKEN);
        let homes = tempfile::tempdir().expect("the OS gives a temporary directory");
        let root = std::fs::canonicalize(homes.path()).expect("the directory just made");
        daemon.set_home(&root.join("home"));
        daemon.set_rho_home(&root.join("rho"));
        Self {
            bridge,
            daemon,
            _homes: homes,
            root,
            folders: Mutex::default(),
        }
    }
}

/// Plays the followed session on the build host. The app reads this build's
/// own UniFFI record encoding; it is not an on-disk compatibility format.
///
/// # Panics
///
/// If the fixture is invalid or its daemon cannot start, connect or attach.
pub fn recorded_timeline(text: &str) -> (String, Vec<u8>) {
    use crate::{Client, ClientEvent, ConnectionState, SessionTimeline, UniFfiTag};

    short_temp_dir();
    let recording = Recording::parse(text).expect("a daemon recording");
    let followed = recording
        .sessions
        .iter()
        .find(|s| s.options.is_some())
        .expect("a followed session");
    let machine = FakeMachine::serving(FakeDaemon::replaying(&recording));
    let client = Client::new();
    client
        .connect(&machine.machine("local".to_owned()))
        .expect("a local machine");
    let timeline = futures::executor::block_on(async {
        loop {
            match client.next_event().await {
                ClientEvent::Connection {
                    state: ConnectionState::Connected,
                    ..
                } => {
                    client
                        .attach("local", &followed.id)
                        .await
                        .expect("attach to the recorded session");
                }
                ClientEvent::Connection {
                    state: ConnectionState::Failed { .. },
                    ..
                } => panic!("cannot connect to the recorded machine"),
                ClientEvent::TimelineReplaced { mut timeline, .. } => {
                    while let Some(key) = timeline.earlier {
                        client
                            .load_earlier("local", &followed.id, key)
                            .await
                            .expect("load recorded history");
                        timeline = client
                            .timeline("local", &followed.id)
                            .expect("a followed session");
                        assert_ne!(
                            timeline.earlier,
                            Some(key),
                            "recorded history did not advance"
                        );
                    }
                    break timeline;
                }
                _ => {}
            }
        }
    });
    assert!(
        !matches!(
            timeline.state,
            crate::TurnState::Running { .. } | crate::TurnState::NeedsYou { .. }
        ),
        "a recording must end with a finished turn"
    );
    let mut bytes = Vec::new();
    <SessionTimeline as uniffi::FfiConverter<UniFfiTag>>::write(timeline, &mut bytes);
    (followed.title.clone().unwrap_or_default(), bytes)
}

#[cfg(test)]
mod settings;

impl FakeMachine {
    /// A bridge with scripted kept shells rather than real processes.
    pub fn start_kept() -> Self {
        let machine = Self::start();
        machine.daemon.enable_kept_shells();
        machine
    }

    /// Script terminal output and inspect input on the other side of the bridge.
    pub fn shells(&self) -> &FakeDaemon {
        &self.daemon
    }
}

impl FakeMachine {
    /// A private bot whose posts can include a session picture.
    pub fn picture_chat() -> Self {
        let machine = Self::start_with_bot();
        machine.save_pictures_session("atlas", "Chart");
        machine.daemon.edit_bot(|b| {
            *b = Some(rho_ui_core::Bot::new(
                "Atlas",
                rho_ui_core::BotFace::Sprout,
                None,
                None,
            ));
        });
        machine.daemon.set_bot_chat("atlas");
        machine
    }
}
