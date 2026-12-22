//! The desktop app's state, shared with the page through `rho-ui serve`
//! ([`super::wire::STATE`]): the page loads the settings and the state
//! database as they are on the server's machine, then sends each change
//! back, as the desktop app writes its own. A change the server never
//! answered goes again over a new connection, so one made while the network
//! was away is saved once it is back. The server also sends the settings
//! when another app changed them.

use std::{
    collections::VecDeque,
    future,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
    time::Duration,
};

use futures::{
    channel::{mpsc, oneshot},
    FutureExt as _, StreamExt as _,
};

use super::{
    settings::{with_changes, without_late_trust, without_trust},
    wire::{self, SettingsFile, StateNews, StateSnapshot, StateWrite, ThemeFile},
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
    /// What the server says of it from then on.
    pub news: mpsc::UnboundedReceiver<SharedNews>,
    /// Resolves once the server has applied every change and closed.
    pub done: StateDone,
}

/// Sends changes to the shared state. Clones send to the same server, in
/// the order called. Once the last goes, the connection closes, after the
/// server applied what was sent.
#[derive(Clone, Debug)]
pub struct StateWriter {
    queue: mpsc::UnboundedSender<StateWrite>,
    /// How many of them were the settings.
    settings: Arc<AtomicU64>,
}

impl StateWriter {
    /// Sends `write`, over a new connection if the last one went. Returns
    /// whether it can: a server that refused that, as one that restarted
    /// does, saves nothing any more ([`NO_SERVER`]).
    pub fn write(&self, write: StateWrite) -> bool {
        if matches!(write, StateWrite::Settings { .. }) {
            self.settings.fetch_add(1, Ordering::Relaxed);
        }
        self.queue.unbounded_send(write).is_ok()
    }

    /// Whether a change to the settings came after the `writes` that
    /// [`SharedNews::Settings`] knows of, which would undo it.
    pub fn wrote_since(&self, writes: u64) -> bool {
        self.settings.load(Ordering::Relaxed) != writes
    }
}

/// Why nothing is saved once the server refused a new connection, as
/// [`SharedNews::Unsaved`] says it.
pub const NO_SERVER: &str = "lost the server that saves them";

/// What the server says of the shared state while the page is open.
#[derive(Debug, PartialEq, Eq)]
pub enum SharedNews {
    /// The settings file, as another app or this page changed it.
    Settings {
        /// Its text.
        text: String,
        /// How many of the page's writes of the settings are in it. If the
        /// page wrote more, other news follows once those are in too.
        writes: u64,
    },
    /// Why the page's last changes aren't saved, in words for people, as
    /// "couldn't write …"; `None` once they are.
    Unsaved(Option<String>),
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
            let (tell, news) = mpsc::unbounded();
            let (finished, done) = oneshot::channel();
            spawn_io(async move {
                if Box::pin(save(&server, socket, queued, tell)).await.is_ok() {
                    let _ = finished.send(());
                }
            });
            Ok(SharedState {
                settings: snapshot.settings,
                themes: snapshot.themes,
                database,
                writer: StateWriter {
                    queue: writer,
                    settings: Arc::default(),
                },
                news,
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
    /// changed it since, for a server from before 0.27, which writes the
    /// text it is sent over the whole file.
    file: String,
}

impl Socket {
    /// Sends `write`, and says whether it went.
    async fn write(&mut self, write: &StateWrite) -> bool {
        let json = match write {
            StateWrite::Settings {
                was: Some(was),
                text,
                number,
            } if self.page.is_none() => {
                self.file = with_changes(&self.file, was, text);
                serde_json::to_string(&StateWrite::Settings {
                    was: None,
                    text: without_trust(&self.file),
                    number: *number,
                })
            }
            _ => serde_json::to_string(write),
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

/// The page's changes on their way to the server. Of the settings, one
/// change is under way at a time: what the next one changes is told from
/// whether that was saved.
#[derive(Default)]
struct Outbox {
    /// Those the server hasn't answered, oldest first.
    waiting: VecDeque<StateWrite>,
    /// How many of them went over the connection there is.
    sent: usize,
    /// The page's settings, if they changed since the change under way.
    latest: Option<String>,
    /// The page's settings as the server last had them, while it doesn't
    /// have the latest.
    saved: Option<String>,
    /// How many changes of the settings came, ever.
    settings: u64,
    /// Why settings, then why anything else, isn't saved.
    problems: [Option<String>; 2],
}

impl Outbox {
    fn add(&mut self, write: StateWrite) {
        match write {
            StateWrite::Settings { was, text, .. } => {
                self.settings += 1;
                self.saved = self.saved.take().or(was);
                self.latest = Some(text);
            }
            StateWrite::Sql { .. } => self.waiting.push_back(write),
        }
    }

    /// The connection the changes were for went, so they come late, over
    /// a new one: they turn no trust in projects on any more.
    fn come_late(&mut self) {
        self.sent = 0;
        let under_way = self.waiting.iter_mut().find_map(|write| match write {
            StateWrite::Settings {
                was: Some(was),
                text,
                ..
            } => Some((was, text)),
            _ => None,
        });
        if let Some((was, text)) = under_way {
            *was = without_late_trust(was, text);
            if let Some(latest) = &self.latest {
                *was = without_late_trust(was, latest);
                *text = without_late_trust(text, latest);
            }
        } else if let (Some(saved), Some(latest)) = (&mut self.saved, &self.latest) {
            *saved = without_late_trust(saved, latest);
        }
    }

    /// Sends over `socket` all that can go now. Returns whether the
    /// connection holds.
    async fn send(&mut self, socket: &mut Socket) -> bool {
        while let Some(write) = self.unsent() {
            if !socket.write(write).await {
                return false;
            }
            self.sent += 1;
            // A server from before 0.27 answers none.
            if socket.page.is_none() {
                self.answered(None);
            }
        }
        true
    }

    /// The next write to send. [`Self::sent`] counts it once it went.
    fn unsent(&mut self) -> Option<&StateWrite> {
        let mut waiting = self.waiting.iter();
        if !waiting.any(|write| matches!(write, StateWrite::Settings { .. })) {
            self.waiting
                .extend(self.latest.take().map(|text| StateWrite::Settings {
                    was: self.saved.clone(),
                    text,
                    number: self.settings,
                }));
        }
        self.waiting.get(self.sent)
    }

    fn is_empty(&self) -> bool {
        self.waiting.is_empty() && self.latest.is_none()
    }

    /// The server is done with the oldest write, and `unsaved` says why if
    /// it didn't save it. Returns what to tell the page, if that is new.
    fn answered(&mut self, unsaved: Option<String>) -> Option<SharedNews> {
        let before = self.problem().cloned();
        let write = self.waiting.pop_front()?;
        self.sent = self.sent.saturating_sub(1);
        let kind = match write {
            StateWrite::Settings { text, .. } => {
                if unsaved.is_none() {
                    self.saved = self.latest.is_some().then_some(text);
                } else if let Some(saved) = &mut self.saved {
                    // It goes along with the next, but for trust.
                    *saved = without_late_trust(saved, &text);
                }
                0
            }
            StateWrite::Sql { .. } => 1,
        };
        self.problems[kind] = unsaved;
        let now = self.problem().cloned();
        (now != before).then_some(SharedNews::Unsaved(now))
    }

    fn problem(&self) -> Option<&String> {
        self.problems.iter().flatten().next()
    }
}

/// What [`save`] waited for.
enum Next {
    /// A change to send, or `None` once no writer is left.
    Write(Option<StateWrite>),
    /// The server said something.
    News(StateNews),
    /// The database again, which only a server from before 0.27 sends to a
    /// page that has it.
    Database,
    /// The connection went, or went silent.
    Gone,
}

/// Sends each change in `writes` over `socket`, in order, until no writer
/// is left and the server applied them all, and passes on to `tell` what
/// the server says. Once the connection goes it opens another. The changes
/// the server never answered go again first: a change sets a row or
/// settings, so applying one twice leaves what applying it once did. The
/// server skips one of the settings that it saved, as another app may have
/// changed the same since.
///
/// # Errors
///
/// The server refused a new connection, so what is left is lost.
async fn save(
    server: &ServerLink,
    socket: Socket,
    mut writes: mpsc::UnboundedReceiver<StateWrite>,
    tell: mpsc::UnboundedSender<SharedNews>,
) -> Result<(), Unopened> {
    let page = socket.page;
    let mut socket = Some(socket);
    let mut outbox = Outbox::default();
    let mut writers_left = true;
    while writers_left || !outbox.is_empty() {
        // A server that answers nothing has no news either.
        if socket.is_none() && (page.is_some() || !outbox.is_empty()) {
            // A network that goes dark again closes nothing.
            let resumed = within(CONNECT_TIMEOUT, Box::pin(open(server, page))).await;
            // What changed meanwhile was for the connection that went.
            while let Some(Some(write)) = writes.next().now_or_never() {
                outbox.add(write);
            }
            match resumed.unwrap_or_else(|_| Err(Unopened::Away("no answer".to_owned()))) {
                Ok((opened, _)) => {
                    outbox.come_late();
                    socket = Some(opened);
                }
                Err(Unopened::Away(_)) => {
                    let next = async {
                        if !writers_left {
                            future::pending::<()>().await;
                        }
                        writes.next().await
                    };
                    match within(REDIAL_WAIT, next).await {
                        Ok(Some(write)) => outbox.add(write),
                        Ok(None) => writers_left = false,
                        Err(_) => {}
                    }
                    continue;
                }
                Err(refused) => {
                    if !outbox.is_empty() {
                        let why = Some(NO_SERVER.to_owned());
                        let _ = tell.unbounded_send(SharedNews::Unsaved(why));
                    }
                    return Err(refused);
                }
            }
        }
        if let Some(open) = &mut socket {
            if !outbox.send(open).await {
                socket = None;
                continue;
            }
        }
        if !writers_left && outbox.is_empty() {
            break;
        }
        let news = async {
            let frame = match &mut socket {
                Some(socket) if outbox.waiting.is_empty() => socket.receive.recv().await,
                Some(socket) => within(ANSWER_WAIT, socket.receive.recv())
                    .await
                    .unwrap_or(None),
                None => future::pending().await,
            };
            match frame {
                Some(Frame::Text(json)) => {
                    serde_json::from_str(&json).map_or(Next::Gone, Next::News)
                }
                Some(Frame::Binary(_)) => Next::Database,
                None => Next::Gone,
            }
        };
        let next = tokio::select! {
            write = writes.next(), if writers_left => Next::Write(write),
            news = news => news,
        };
        match next {
            Next::Write(None) => writers_left = false,
            Next::Write(Some(write)) => outbox.add(write),
            Next::News(StateNews::Answer { unsaved }) => {
                if let Some(news) = outbox.answered(unsaved) {
                    let _ = tell.unbounded_send(news);
                }
            }
            Next::News(StateNews::Settings { text }) => {
                // Else it lacks a change of the page's. The server sends it
                // again after that.
                if outbox.saved.is_none() {
                    let writes = outbox.settings;
                    let _ = tell.unbounded_send(SharedNews::Settings { text, writes });
                }
            }
            Next::Database => {}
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

#[cfg(test)]
mod tests {
    use super::{with_changes, Outbox, SharedNews, StateWrite};

    /// The page's settings go through `texts`, all before the server answers
    /// the first change, and it fails to save the first `fails` it gets.
    /// Returns the file, another app's setting in it, once it answered all.
    fn file_after(texts: &[&str], mut fails: usize) -> String {
        let mut file = format!("{}\nother = 1\n", texts[0]);
        let mut outbox = Outbox::default();
        for change in texts.windows(2) {
            outbox.add(StateWrite::Settings {
                was: Some(change[0].to_owned()),
                text: change[1].to_owned(),
                number: 0,
            });
            outbox.unsent();
        }
        while let Some(write) = outbox.unsent().cloned() {
            let StateWrite::Settings {
                was: Some(was),
                text,
                ..
            } = write
            else {
                panic!("a change of the settings");
            };
            assert!(outbox.saved.is_some(), "the file lacks a change");
            if fails > 0 {
                fails -= 1;
                let why = Some("couldn't write".to_owned());
                let told = outbox.answered(why.clone());
                assert_eq!(told, Some(SharedNews::Unsaved(why)));
            } else {
                file = with_changes(&file, &was, &text);
                outbox.answered(None);
            }
        }
        assert_eq!(outbox.saved, None, "all is in");
        assert_eq!(outbox.problem(), None);
        file
    }

    /// Whether or not the first of several changes saves, the file ends up
    /// as the page has it, a change taken back too.
    #[test]
    fn changes_in_quick_succession_all_count() {
        for fails in [0, 1] {
            assert_eq!(
                file_after(&["size = 1", "size = 2", "size = 1"], fails),
                "size = 1\nother = 1\n"
            );
            assert_eq!(
                file_after(&["size = 1", "size = 2", "size = 2\nfont = a"], fails),
                "size = 2\nother = 1\nfont = a\n"
            );
        }
    }

    /// Trust in projects that a person turns on is saved at once or not at
    /// all: another may have turned it off by the time a new connection, or
    /// the next change, brings it. The rest of the change is saved.
    #[test]
    fn trust_turned_on_is_never_saved_late() {
        let change = |was: &str, text: &str| StateWrite::Settings {
            was: Some(was.to_owned()),
            text: text.to_owned(),
            number: 0,
        };
        let on = "size = 2\nlocal.trust_project_hooks = true\n";
        let next = "size = 2\nlocal.trust_project_hooks = true\nfont = a\n";
        let saves = |outbox: &mut Outbox, file: &str| match outbox.unsent() {
            Some(StateWrite::Settings {
                was: Some(was),
                text,
                ..
            }) => with_changes(file, was, text),
            other => panic!("a change of the settings, not {other:?}"),
        };

        let mut outbox = Outbox::default();
        outbox.add(change("size = 1\n", on));
        assert_eq!(saves(&mut outbox, "size = 1\n"), on, "at once");
        // More changes come while that one is under way, and it is lost.
        outbox.add(change(on, next));
        outbox.come_late();
        let file = saves(&mut outbox, "size = 1\n");
        assert_eq!(file, "size = 2\n");
        outbox.answered(None);
        assert_eq!(saves(&mut outbox, &file), "size = 2\nfont = a\n");

        let mut outbox = Outbox::default();
        outbox.add(change("size = 1\n", on));
        outbox.unsent();
        outbox.answered(Some("couldn't write".to_owned()));
        outbox.add(change(on, next));
        assert_eq!(
            saves(&mut outbox, "size = 1\n"),
            "size = 2\nfont = a\n",
            "with the next change"
        );

        // Nothing was under way yet.
        let mut outbox = Outbox::default();
        outbox.add(change("size = 1\n", on));
        outbox.come_late();
        assert_eq!(saves(&mut outbox, "size = 1\n"), "size = 2\n");
    }
}
