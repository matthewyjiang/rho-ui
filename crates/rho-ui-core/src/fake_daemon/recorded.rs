//! Sessions recorded from a real rho daemon, and a fake daemon that serves
//! them as that daemon did.
//!
//! A [`Recording`] holds what one daemon said: its version, its saved
//! sessions as its list gave them, and for the session a [`Recorder`]
//! followed, every event the daemon sent while its turn ran, with the
//! session's options, less the models it may switch to and its auth
//! profile. It is kept as JSON Lines, one record a line, each
//! event as rho-protocol decoded it. [`FakeDaemon::replaying`] serves one: its
//! list holds the recorded sessions alone, each saved as long before the
//! daemon started as it was before the recording, and an attach replays the
//! followed session's events as a saved session's, each with the time the
//! daemon sent it: the cards the turn showed live, an edit's diff among
//! them, which rho's saved transcripts don't keep.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    process::Command,
    sync::mpsc,
    thread::JoinHandle,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use rho_protocol::{
    methods::{
        self, SessionEventEnvelope, SessionListParams, SessionObserveParams, SessionOptions,
        ToolContent,
    },
    ClientHello, ClientInfo, DaemonNotification, JobState, SessionEvent,
};
use serde::{Deserialize, Serialize};

use super::{unix_now, FakeDaemon, FakeSession, Script, Stamp, State};
use crate::platform::endpoint::connect_running;

/// What one rho daemon said, as [`Recorder`] recorded it.
#[derive(Clone, Debug, PartialEq)]
pub struct Recording {
    /// The daemon's version, as its hello gave it.
    pub version: String,
    /// Its saved sessions, newest first.
    pub sessions: Vec<RecordedSession>,
    /// The followed session's events, in the order they came.
    pub events: Vec<SessionEventEnvelope>,
}

/// One saved session of a [`Recording`], as the daemon's list gave it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecordedSession {
    /// Its ID.
    pub id: String,
    /// Its folder.
    pub cwd: PathBuf,
    /// Its title, if rho named it.
    pub title: Option<String>,
    /// How long before the recording it was last saved, in seconds.
    pub age_secs: u64,
    /// The files git tracked in its folder, for a test to lay the folder
    /// out where it replays, so its paths link.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<String>,
    /// For the followed session, its options, as its attach gave them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub options: Option<SessionOptions>,
    /// For the followed session, its turn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn: Option<RecordedTurn>,
}

/// The turn a [`Recorder`] followed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecordedTurn {
    /// The ID of its prompt's message, which keys a client's turn times.
    pub prompt: String,
    /// How long it ran, from its start to its end, in milliseconds.
    pub took_ms: u64,
}

/// A file the followed turn changed, as its edits' diffs had it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordedChange {
    /// The file, as the daemon named it.
    pub path: PathBuf,
    /// Its text before the turn's first edit of it; `None` for a new file.
    pub before: Option<String>,
    /// Its text after the turn's last edit of it.
    pub after: String,
}

/// A line of a recording's file.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Line {
    Daemon { version: String },
    Session(Box<RecordedSession>),
    Event(Box<SessionEventEnvelope>),
}

impl Recording {
    /// Reads a recording from the JSON Lines [`Self::to_jsonl`] wrote.
    ///
    /// # Errors
    ///
    /// Fails on a line that isn't a record, naming it, or a file that names
    /// no daemon.
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut version = None;
        let (mut sessions, mut events) = (Vec::new(), Vec::new());
        for (ix, line) in text.lines().enumerate() {
            match serde_json::from_str(line).map_err(|error| format!("line {}: {error}", ix + 1))? {
                Line::Daemon { version: v } => version = Some(v),
                Line::Session(session) => sessions.push(*session),
                Line::Event(event) => events.push(*event),
            }
        }
        let version = version.ok_or("no daemon line")?;
        Ok(Self {
            version,
            sessions,
            events,
        })
    }

    /// Each file the followed turn changed, by path, as the diffs of its
    /// edits' cards had it: the text before the first and after the last.
    pub fn changes(&self) -> Vec<RecordedChange> {
        let mut changes = BTreeMap::<PathBuf, RecordedChange>::new();
        let diffs = self
            .events
            .iter()
            .filter_map(|event| match &event.params.event {
                SessionEvent::ToolCall(call) => call.content.as_ref(),
                _ => None,
            });
        for content in diffs.flatten() {
            let ToolContent::Diff {
                path,
                old_text,
                new_text,
                ..
            } = content
            else {
                continue;
            };
            changes
                .entry(path.clone())
                .or_insert_with(|| RecordedChange {
                    path: path.clone(),
                    before: old_text.clone(),
                    after: String::new(),
                })
                .after
                .clone_from(new_text);
        }
        changes.into_values().collect()
    }

    /// The recording as JSON Lines: the daemon, its sessions, then the
    /// followed session's events in the order they came.
    ///
    /// # Panics
    ///
    /// Never: every record is JSON.
    pub fn to_jsonl(&self) -> String {
        let daemon = Line::Daemon {
            version: self.version.clone(),
        };
        let sessions = self
            .sessions
            .iter()
            .map(|session| Line::Session(Box::new(session.clone())));
        let events = self
            .events
            .iter()
            .map(|event| Line::Event(Box::new(event.clone())));
        let mut jsonl = String::new();
        for line in std::iter::once(daemon).chain(sessions).chain(events) {
            jsonl.push_str(&serde_json::to_string(&line).expect("a record is JSON"));
            jsonl.push('\n');
        }
        jsonl
    }
}

impl FakeDaemon {
    /// Starts a daemon that serves `recording`: it reports the recorded
    /// version and holds the recorded sessions alone, each saved as long
    /// ago as the recording says, and the followed one with its options and
    /// its events, saved, as a daemon loads a session from its file. Every
    /// other request is answered as [`FakeDaemon::start`]'s are, and a
    /// recorded session's options don't change.
    ///
    /// # Panics
    ///
    /// As [`FakeDaemon::start`] does.
    pub fn replaying(recording: &Recording) -> Self {
        let mut state = State::new(Script::default());
        state.sessions.clear();
        recording.version.clone_into(&mut state.version);
        let now = unix_now();
        for recorded in &recording.sessions {
            let mut session = FakeSession::new(
                &recorded.cwd.to_string_lossy(),
                recorded.title.as_deref(),
                now.saturating_sub(recorded.age_secs),
            );
            session.settings.recorded = recorded.options.clone().map(Box::new);
            let events = recording
                .events
                .iter()
                .filter(|event| event.params.session.as_str() == recorded.id);
            for event in events {
                session.publish_as(
                    event.params.event.clone(),
                    Stamp::Recorded(event.at, event.notification.clone()),
                    event.origin.clone(),
                );
            }
            session.reload();
            state.sessions.insert(recorded.id.clone(), session);
        }
        let dir = tempfile::tempdir().expect("a temporary directory for the fake daemon");
        let socket = super::endpoint_of(dir.path());
        Self::serve(state, socket, dir)
    }
}

/// Follows one session of a real rho daemon while another client runs its
/// turn, keeping every event the daemon sends it, on a thread of its own.
#[derive(Debug)]
pub struct Recorder {
    thread: JoinHandle<Result<Recording, String>>,
}

/// After the turn ends, how long [`Recorder`] waits for rho to title the
/// session: its title model answers in a few seconds.
const TITLE_WAIT: Duration = Duration::from_secs(60);

impl Recorder {
    /// Follows session `session` of the daemon of rho home `home`, which
    /// must run, returning once the daemon follows it for this recorder, so
    /// a prompt sent next is recorded whole. The recording ends once the
    /// session's turn ended, it went idle and rho titled it, or
    /// [`TITLE_WAIT`] after it went idle.
    ///
    /// # Panics
    ///
    /// If the daemon can't be reached or refuses to follow the session.
    pub fn follow(home: PathBuf, session: &str) -> Self {
        let (ready, following) = mpsc::channel();
        let session = methods::SessionId::new(session);
        let thread = std::thread::spawn(move || {
            runtime().block_on(async move {
                let (client, notifications, hello) = connect(&home).await?;
                let mut notifications = notifications.with_session_event_envelopes();
                let observed = client
                    .request::<methods::SessionObserve>(&SessionObserveParams {
                        session: session.clone(),
                        after: None,
                    })
                    .await
                    .map_err(|error| format!("following {session}: {error}"))?;
                let _ = ready.send(());
                let (turn, events) = follow_turn(&mut notifications, &session).await?;
                let mut recording = list_sessions(&client, &hello.daemon.version).await?;
                let followed = recording
                    .sessions
                    .iter_mut()
                    .find(|recorded| recorded.id == session.as_str())
                    .ok_or("the followed session isn't listed")?;
                followed.options = Some(public(observed.options));
                followed.turn = Some(turn);
                recording.events = events;
                Ok(recording)
            })
        });
        let recorder = Self { thread };
        if following.recv().is_err() {
            // The thread ended before following: its error says why.
            recorder.finish();
            unreachable!("a recorder that never followed fails");
        }
        recorder
    }

    /// The recording, once the turn ended and the session has its title.
    ///
    /// # Panics
    ///
    /// If following failed.
    pub fn finish(self) -> Recording {
        self.thread
            .join()
            .expect("the recorder doesn't panic")
            .unwrap_or_else(|error| panic!("the recorder failed: {error}"))
    }

    /// The saved sessions of the daemon of rho home `home`, which must run,
    /// with no events.
    ///
    /// # Panics
    ///
    /// If the daemon can't be reached or listed.
    pub fn list(home: &Path) -> Recording {
        runtime()
            .block_on(async {
                let (client, _, hello) = connect(home).await?;
                list_sessions(&client, &hello.daemon.version).await
            })
            .unwrap_or_else(|error| panic!("listing {}: {error}", home.display()))
    }
}

/// `options` with no more of the user's setup than a replay shows: the
/// model in use alone of the models it may switch to, and no auth profile.
fn public(mut options: SessionOptions) -> SessionOptions {
    let model = &mut options.model;
    let current = model.current.clone();
    model.available.retain(|choice| choice.model == current);
    model.auth.clear();
    options
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a runtime for the recorder")
}

async fn connect(
    home: &Path,
) -> Result<
    (
        rho_protocol::Client,
        rho_protocol::Notifications,
        rho_protocol::HelloResponse,
    ),
    String,
> {
    let hello = ClientHello::frontend(ClientInfo {
        name: "rho-ui-recorder".to_owned(),
        version: env!("CARGO_PKG_VERSION").to_owned(),
    });
    connect_running(home.to_owned(), hello)
        .await
        .map_err(|error| error.to_string())
}

/// `session`'s turn and every event the daemon sent it, until the turn
/// ended, the session went idle and rho titled it, or [`TITLE_WAIT`] after
/// it went idle.
async fn follow_turn(
    notifications: &mut rho_protocol::Notifications,
    session: &methods::SessionId,
) -> Result<(RecordedTurn, Vec<SessionEventEnvelope>), String> {
    let mut events = Vec::new();
    let (mut prompt, mut began, mut ended) = (None, None, None);
    let (mut idle, mut titled) = (false, false);
    loop {
        let next = match (idle, titled) {
            (true, true) => break,
            (true, false) => tokio::time::timeout(TITLE_WAIT, notifications.recv())
                .await
                .unwrap_or(None),
            (false, _) => notifications.recv().await,
        };
        let Some(notification) = next else {
            if idle {
                break;
            }
            return Err("the daemon closed the connection mid-turn".to_owned());
        };
        let DaemonNotification::SessionEventEnvelope(envelope) = notification else {
            continue;
        };
        if envelope.params.session != *session {
            continue;
        }
        match &envelope.params.event {
            SessionEvent::UserMessage { message, .. } if prompt.is_none() => {
                prompt = Some(message.as_str().to_owned());
            }
            SessionEvent::State {
                state: JobState::Running,
                ..
            } if began.is_none() => began = envelope.at,
            // The ended turn's state follows its end.
            SessionEvent::State { .. } if ended.is_some() => idle = true,
            SessionEvent::TurnEnded { .. } => ended = Some(envelope.at),
            SessionEvent::TitleChanged { .. } => titled = true,
            _ => {}
        }
        events.push(envelope);
    }
    let took_ms = match (began, ended.flatten()) {
        (Some(began), Some(ended)) => ended.saturating_sub(began),
        _ => return Err("the turn's start or end had no time".to_owned()),
    };
    let turn = RecordedTurn {
        prompt: prompt.ok_or("the turn had no prompt")?,
        took_ms,
    };
    Ok((turn, events))
}

/// The daemon's saved sessions, each with its age and its folder's files.
async fn list_sessions(client: &rho_protocol::Client, version: &str) -> Result<Recording, String> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs());
    let listed = client
        .request::<methods::SessionList>(&SessionListParams::default())
        .await
        .map_err(|error| format!("listing sessions: {error}"))?;
    let sessions = listed
        .sessions
        .into_iter()
        .map(|summary| RecordedSession {
            id: summary.session.as_str().to_owned(),
            files: tracked_files(&summary.cwd),
            cwd: summary.cwd,
            title: summary.title,
            age_secs: now.saturating_sub(summary.updated_at),
            options: None,
            turn: None,
        })
        .collect();
    Ok(Recording {
        version: version.to_owned(),
        sessions,
        events: Vec::new(),
    })
}

/// The files git tracks in `cwd`, or none outside a repository.
fn tracked_files(cwd: &Path) -> Vec<String> {
    Command::new("git")
        .arg("-C")
        .arg(cwd)
        .arg("ls-files")
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| {
            String::from_utf8_lossy(&output.stdout)
                .lines()
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}
