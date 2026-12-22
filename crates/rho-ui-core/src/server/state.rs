//! The desktop app's state, shared with the page through `rho-ui serve`
//! ([`super::wire::STATE`]): the page loads the settings and the state
//! database as they are on the server's machine, then sends each change
//! back, as the desktop app writes its own. A change the server never
//! answered goes again over a new connection, so one made while the network
//! was away is saved once it is back.

use std::{collections::VecDeque, future, time::Duration};

use futures::{
    channel::{mpsc, oneshot},
    StreamExt as _,
};

use super::{
    wire::{self, SettingsFile, StateSnapshot, StateWrite, ThemeFile},
    ws::{self, Frame, Unopened},
    ServerLink, ServerTarget,
};
use crate::{
    connection::CONNECT_TIMEOUT,
    exec::{on_io, spawn_io, within},
    DaemonError, REDIAL_WAIT,
};

/// How long the server may take to answer a change before it is sent again
/// over a new connection: as long as a daemon's connection may be silent
/// (`heartbeat.rs`). Writing one takes the server about 10 ms.
const ANSWER_WAIT: Duration = Duration::from_secs(5);

/// The state on the server's machine, as it was when opened, and where to
/// send changes to it.
#[derive(Debug)]
pub struct SharedState {
    /// The settings file.
    pub settings: SettingsFile,
    /// The custom theme files.
    pub themes: Vec<ThemeFile>,
    /// The state database's image, for SQLite to deserialize, in rollback
    /// journal mode, as an image in memory can't use a WAL.
    pub database: Vec<u8>,
    /// Sends changes to the server, in order.
    pub writer: StateWriter,
    /// Resolves once the server has applied every change and closed.
    pub done: StateDone,
}

/// Sends changes to the shared state. Clones send to the same server, in
/// the order called. Once the last goes, the connection closes, after the
/// server applied what was sent.
#[derive(Clone, Debug)]
pub struct StateWriter(mpsc::UnboundedSender<Queued>);

/// What a [`StateWriter`] hands on.
#[derive(Debug)]
enum Queued {
    Write(StateWrite),
    /// [`StateWriter::loaded`]'s text.
    Loaded(String),
}

impl StateWriter {
    /// Sends `write`, over a new connection if the last one went. It is
    /// lost if the server refuses that, as one that restarted does.
    pub fn write(&self, write: StateWrite) {
        let _ = self.0.unbounded_send(Queued::Write(write));
    }

    /// Says how the page itself writes the settings it loaded, `text`, which
    /// may name more than their file did. What a later
    /// [`StateWrite::Settings`] changes is told from this.
    pub fn loaded(&self, text: String) {
        let _ = self.0.unbounded_send(Queued::Loaded(text));
    }
}

/// When the server is done with the shared state; see [`SharedState::done`].
/// A browser holds its writer as long as the page is open, so there it
/// resolves only once the server refused a new connection, and nothing is
/// saved any more.
#[derive(Debug)]
pub struct StateDone(oneshot::Receiver<()>);

impl StateDone {
    /// Waits until the server has applied every change and closed, or
    /// refused a new connection.
    pub async fn wait(self) {
        let _ = self.0.await;
    }
}

impl ServerTarget {
    /// Loads the state on the server's machine, and keeps a connection to
    /// send changes back on. It is the server's own state, whatever
    /// machine this target names.
    ///
    /// # Errors
    ///
    /// [`DaemonError::Unreachable`] if the server can't be reached or says
    /// something else.
    ///
    /// # Panics
    ///
    /// Never: a [`StateWrite`] always encodes as JSON.
    pub async fn open_state(&self) -> Result<SharedState, DaemonError> {
        let server = self.link();
        on_io(async move {
            let failed = |why: &dyn std::fmt::Display| {
                let name = server.name();
                DaemonError::Unreachable(format!(
                    "couldn't load rho-ui's state through {name}: {why}"
                ))
            };
            let (mut socket, snapshot) = Box::pin(open(&server, None))
                .await
                .map_err(|error| failed(&error))?;
            let Some(Frame::Binary(database)) = socket.receive.recv().await else {
                return Err(failed(&"it sent no database"));
            };
            let (writer, queued) = mpsc::unbounded();
            let (finished, done) = oneshot::channel();
            spawn_io(async move {
                if Box::pin(save(&server, socket, queued)).await.is_ok() {
                    let _ = finished.send(());
                }
            });
            Ok(SharedState {
                settings: snapshot.settings,
                themes: snapshot.themes,
                database,
                writer: StateWriter(writer),
                done: StateDone(done),
            })
        })
        .await?
    }
}

/// A connection to [`wire::STATE`], once it sent the state.
struct Socket {
    send: ws::Send,
    receive: ws::Receive,
    /// The page's number ([`StateSnapshot::page`]). A server that gives one
    /// answers each change.
    page: Option<u64>,
    /// The settings file's text, as the server sent it and this connection
    /// changed it since.
    file: String,
}

impl Socket {
    /// Sends `write`, and says whether it went. Of the settings, only what
    /// the page changed since `was`, which it then moves on: the page
    /// writes them whole, so one that was away would undo what others saved
    /// meanwhile.
    async fn write(&mut self, write: &StateWrite, was: &mut String) -> bool {
        let json = match write {
            StateWrite::Settings { text } => {
                self.file = with_changes(&self.file, was, text);
                was.clone_from(text);
                serde_json::to_string(&StateWrite::Settings {
                    text: self.file.clone(),
                })
            }
            StateWrite::Sql { .. } => serde_json::to_string(write),
        };
        let json = json.expect("a StateWrite is plain JSON");
        self.send.send_text(&json).await.is_ok()
    }
}

/// Opens one, in place of the page's last if it is `page`, and returns what
/// it sent first.
///
/// # Errors
///
/// [`Unopened::Refused`] also if the server sent something else.
async fn open(server: &ServerLink, page: Option<u64>) -> Result<(Socket, StateSnapshot), Unopened> {
    let page = page.map(|page| page.to_string());
    let query: Vec<_> = page.iter().map(|page| ("page", page.as_str())).collect();
    let (send, mut receive) =
        ws::open(&server.url(wire::STATE, &query), &server.target.token).await?;
    let closed = || Unopened::Away("it closed before it sent the state".to_owned());
    let unread = |why: String| Unopened::Refused(why);
    let snapshot: StateSnapshot = match receive.recv().await.ok_or_else(closed)? {
        Frame::Text(json) => serde_json::from_str(&json)
            .map_err(|error| unread(format!("its settings didn't read: {error}")))?,
        Frame::Binary(_) => return Err(unread("it sent no settings".to_owned())),
    };
    let socket = Socket {
        send,
        receive,
        page: snapshot.page,
        file: match &snapshot.settings {
            SettingsFile::Text { text } => text.clone(),
            SettingsFile::Missing | SettingsFile::Unreadable { .. } => String::new(),
        },
    };
    Ok((socket, snapshot))
}

/// The settings file `file` with only what the page changed, from `was` to
/// `now`. A machine goes whole, as one line of it alone would make one.
fn with_changes(file: &str, was: &str, now: &str) -> String {
    let (mut merged, was, mut now) = (entries(file), entries(was), entries(now));
    let find = |entries: &[Entry], key: &str| {
        let entry = entries.iter().find(|entry| entry.key == key);
        entry.map(|entry| entry.lines.clone())
    };
    let gone = |key: &str| find(&was, key).is_some() && find(&now, key).is_none();
    merged.retain(|entry| !gone(&entry.key));
    now.retain(|entry| find(&was, &entry.key).as_ref() != Some(&entry.lines));
    for changed in now {
        match merged.iter_mut().find(|entry| entry.key == changed.key) {
            Some(entry) => *entry = changed,
            None => merged.push(changed),
        }
    }
    let lines = merged.into_iter().flat_map(|entry| entry.lines);
    lines.flat_map(|line| [line, "\n".to_owned()]).collect()
}

/// Lines of the settings file that go together: a machine's, whose key is
/// `machine.ID`, or a setting's one.
struct Entry {
    key: String,
    lines: Vec<String>,
}

/// The entries of the settings file `text`, in order.
fn entries(text: &str) -> Vec<Entry> {
    let mut entries: Vec<Entry> = Vec::new();
    for line in text.lines() {
        let key = line.split('=').next().unwrap_or_default().trim();
        let machine = key.rsplit_once('.').map(|(machine, _)| machine);
        let of = machine.filter(|machine| machine.starts_with("machine."));
        let (key, line) = (of.unwrap_or(key), line.to_owned());
        match entries.iter_mut().find(|entry| entry.key == key) {
            Some(entry) => entry.lines.push(line),
            None => entries.push(Entry {
                key: key.to_owned(),
                lines: vec![line],
            }),
        }
    }
    entries
}

/// The server has `write`: if it is the settings, they are what the page
/// last knew them as.
fn saved(write: StateWrite, known: &mut String) {
    if let StateWrite::Settings { text } = write {
        *known = text;
    }
}

/// What [`save`] waited for.
enum Next {
    /// A change to send, or `None` once no writer is left.
    Write(Option<Queued>),
    /// The server's answer to the oldest change it has yet to answer.
    Answer,
    /// The connection went, or went silent.
    Gone,
}

/// Sends each change in `writes` over `socket`, in order, until no writer
/// is left and the server applied them all. Once the connection goes, the
/// next change opens another, as do those the server never answered, which
/// go again first: a change sets a row or settings, so applying one twice
/// leaves what applying it once did.
///
/// # Errors
///
/// The server refused a new connection, so what is left is lost.
async fn save(
    server: &ServerLink,
    socket: Socket,
    mut writes: mpsc::UnboundedReceiver<Queued>,
) -> Result<(), Unopened> {
    // The page's settings as the server last had them, and as last sent.
    let mut known = socket.file.clone();
    let mut sent_as = known.clone();
    let page = socket.page;
    let mut socket = Some(socket);
    // The changes not sent yet, or sent and not answered.
    let mut unsaved: VecDeque<StateWrite> = VecDeque::new();
    let mut writers_left = true;
    loop {
        if socket.is_none() && !unsaved.is_empty() {
            // A network that goes dark again closes nothing.
            let resumed = within(CONNECT_TIMEOUT, Box::pin(open(server, page))).await;
            match resumed.unwrap_or_else(|_| Err(Unopened::Away("no answer".to_owned()))) {
                Ok((mut opened, _)) => {
                    sent_as.clone_from(&known);
                    let mut sent = true;
                    for write in &unsaved {
                        sent = sent && opened.write(write, &mut sent_as).await;
                    }
                    if sent && page.is_none() {
                        for write in unsaved.drain(..) {
                            saved(write, &mut known);
                        }
                    }
                    socket = sent.then_some(opened);
                }
                Err(Unopened::Away(_)) => {}
                Err(refused) => return Err(refused),
            }
            if socket.is_none() {
                let _ = within(REDIAL_WAIT, future::pending::<()>()).await;
                continue;
            }
        }
        if !writers_left && unsaved.is_empty() {
            break;
        }
        let answer = async {
            match &mut socket {
                Some(socket) if unsaved.is_empty() => socket.receive.recv().await,
                Some(socket) => within(ANSWER_WAIT, socket.receive.recv())
                    .await
                    .unwrap_or(None),
                None => future::pending().await,
            }
        };
        let next = tokio::select! {
            write = writes.next(), if writers_left => Next::Write(write),
            answer = answer => answer.map_or(Next::Gone, |_| Next::Answer),
        };
        match next {
            Next::Write(None) => writers_left = false,
            Next::Write(Some(Queued::Loaded(text))) => {
                known.clone_from(&text);
                sent_as = text;
            }
            Next::Write(Some(Queued::Write(write))) => {
                let sent = match &mut socket {
                    Some(socket) => socket.write(&write, &mut sent_as).await,
                    None => false,
                };
                if !sent {
                    socket = None;
                }
                if !sent || page.is_some() {
                    unsaved.push_back(write);
                } else {
                    saved(write, &mut known);
                }
            }
            Next::Answer => {
                if let Some(write) = unsaved.pop_front() {
                    saved(write, &mut known);
                }
            }
            Next::Gone => socket = None,
        }
    }
    if let Some(mut socket) = socket {
        // The server closes once it applied what came before.
        socket.send.close().await;
        while socket.receive.recv().await.is_some() {}
    }
    Ok(())
}
