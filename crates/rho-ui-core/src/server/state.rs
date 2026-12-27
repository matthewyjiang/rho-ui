//! The desktop app's state, shared with the page through `rho-ui serve`
//! ([`super::wire::STATE`]): the page loads the settings and the state
//! database as they are on the server's machine, then sends each change
//! back, as the desktop app writes its own. A change the server never
//! answered goes again over a new connection, so one made while the network
//! was away is saved once it is back, but for a custom theme, whose sender
//! hears that it was lost. The server also sends the settings and the custom
//! themes when they change.

use std::{
    collections::VecDeque,
    future::{self, Future},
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
    settings::with_changes,
    wire::{self, SettingsFile, StateNews, StateSnapshot, StateWrite, ThemeFile},
    ws::{self, Frame, Unopened},
    ServerLink, ServerTarget,
};
use crate::{
    connection::CONNECT_TIMEOUT,
    exec::{on_io, spawn_io, within},
    panel::PanelFolder,
    DaemonError, REDIAL_WAIT,
};

/// How long the server may take to answer a change before it is sent again
/// over a new connection: as long as a daemon's connection may be silent
/// (`heartbeat.rs`). Writing a change takes the server about 10 ms.
const ANSWER_WAIT: Duration = Duration::from_secs(5);

/// The slowest a theme may go to the server before the connection counts as
/// lost, in bytes a millisecond: GPRS, at 40 kbit/s. The largest then has
/// 31 s.
const SLOWEST: usize = 5;

/// The state on the server's machine, as it was when opened, and where to
/// send changes to it.
#[derive(Debug)]
pub struct SharedState {
    /// The settings file.
    pub settings: SettingsFile,
    /// The custom theme files.
    pub themes: Vec<ThemeFile>,
    /// The folder they are in there, to show a person; `None` if the server
    /// is too old to take one ([`StateWriter::add_theme`]).
    pub themes_folder: Option<String>,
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
    queue: mpsc::UnboundedSender<Queued>,
    /// How many of them were the settings.
    settings: Arc<AtomicU64>,
    /// [`Outbox::saved_settings`].
    saved_settings: Arc<AtomicU64>,
}

/// What a [`StateWriter`] passes on.
#[derive(Debug)]
enum Queued {
    Change(Change),
    /// Told once the server answered every change before it.
    Synced(oneshot::Sender<()>),
}

/// What the page has for the server.
#[derive(Debug)]
struct Change {
    write: StateWrite,
    /// Takes whether the server saved it, or why not, in words for people,
    /// where someone waits for that.
    answer: Option<oneshot::Sender<Result<(), String>>>,
}

impl From<StateWrite> for Change {
    fn from(write: StateWrite) -> Self {
        Self {
            write,
            answer: None,
        }
    }
}

impl StateWriter {
    /// Sends `write`, over a new connection if the last one went. Returns
    /// whether it can: a server that refused that, as one that restarted
    /// does, saves nothing any more ([`NO_SERVER`]).
    pub fn write(&self, write: StateWrite) -> bool {
        if matches!(write, StateWrite::Settings { .. }) {
            self.settings.fetch_add(1, Ordering::Relaxed);
        }
        self.queue
            .unbounded_send(Queued::Change(write.into()))
            .is_ok()
    }

    /// Waits until the server has answered every change so far, or refused
    /// a new connection. While it can't be reached, this waits on.
    pub async fn synced(&self) {
        let (tell, synced) = oneshot::channel();
        if self.queue.unbounded_send(Queued::Synced(tell)).is_ok() {
            let _ = synced.await;
        }
    }

    /// Adds a custom theme file, `text`, on the server's machine, which
    /// names it. Unlike other changes, one the server didn't answer isn't
    /// sent again: adding a theme that is there already changes nothing, so
    /// a person can. Only for a server that has a
    /// [`SharedState::themes_folder`].
    ///
    /// # Errors
    ///
    /// Says why it wasn't added, in words for people, or that the server
    /// went before it said.
    pub fn add_theme(
        &self,
        text: String,
    ) -> impl Future<Output = Result<(), String>> + Send + 'static {
        let (answer, answered) = oneshot::channel();
        let _ = self.queue.unbounded_send(Queued::Change(Change {
            write: StateWrite::Theme { text },
            answer: Some(answer),
        }));
        async move { answered.await.unwrap_or_else(|_| Err(LOST.to_owned())) }
    }

    /// Whether a change to the settings came after the `writes` that
    /// [`SharedNews::Settings`] knows of, which would undo it.
    pub fn wrote_since(&self, writes: u64) -> bool {
        self.settings.load(Ordering::Relaxed) != writes
    }

    /// Whether the server saved the page's last change to the settings, as
    /// far as the page heard.
    pub fn saved_settings(&self) -> bool {
        !self.wrote_since(self.saved_settings.load(Ordering::Relaxed))
    }
}

/// Why nothing is saved once the server refused a new connection, as
/// [`SharedNews::Unsaved`] says it.
pub const NO_SERVER: &str = "lost the server that saves them";

/// Why a theme wasn't added when the server went before it said.
const LOST: &str = "the connection to rho-ui serve was lost";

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
    /// Why the server never takes a change of the page's settings, in words
    /// for people. The settings without it follow as [`Self::Settings`].
    Refused(String),
    /// The custom theme files, which changed.
    Themes(Vec<ThemeFile>),
    /// The user's panels, some of which changed.
    Panels(Vec<PanelFolder>),
    /// It said something that doesn't read, and why; the page connects
    /// again.
    Garbled(String),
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
                let why = format!("couldn't load Rho UI's state through {name}: {why}");
                // Some reasons are whole sentences, and this is part of one.
                DaemonError::Unreachable(why.trim_end_matches('.').to_owned())
            };
            let (mut socket, snapshot) = Box::pin(open(&server, None, &[]))
                .await
                .map_err(|error| failed(&error))?;
            let Some(Frame::Binary(database)) = socket.receive.recv().await else {
                return Err(failed(&"it sent no database"));
            };
            let (writer, queued) = mpsc::unbounded();
            let (tell, news) = mpsc::unbounded();
            let (finished, done) = oneshot::channel();
            let outbox = Outbox {
                themes: snapshot.themes.clone(),
                ..Outbox::default()
            };
            let saved_settings = Arc::clone(&outbox.saved_settings);
            spawn_io(async move {
                let saved = save(&server, socket, outbox, queued, tell);
                let saved = Box::pin(saved).await;
                if saved.is_ok() {
                    let _ = finished.send(());
                }
            });
            Ok(SharedState {
                settings: snapshot.settings,
                themes: snapshot.themes,
                themes_folder: snapshot.themes_folder,
                database,
                writer: StateWriter {
                    queue: writer,
                    settings: Arc::default(),
                    saved_settings,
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
    /// What the server says next, or that it is gone if it says nothing
    /// for as long as `silence`.
    async fn hear(&mut self, silence: Option<Duration>) -> Next {
        let frame = self.receive.recv();
        let frame = match silence {
            Some(silence) => within(silence, frame).await.unwrap_or(None),
            None => frame.await,
        };
        match frame {
            Some(Frame::Text(json)) => serde_json::from_str(&json)
                .map_or_else(|error| Next::Gone(Some(error.to_string())), Next::News),
            Some(Frame::Binary(_)) => Next::Database,
            None => Next::Gone(None),
        }
    }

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
                    text: self.file.clone(),
                    number: *number,
                })
            }
            _ => serde_json::to_string(write),
        };
        let json = json.expect("a StateWrite is plain JSON");
        self.send.send_text(&json).await.is_ok()
    }
}

/// Opens one, in place of the page's last if it is `page`, which has
/// `themes`, and returns what it sent first.
///
/// # Errors
///
/// [`Unopened::Refused`] also if the server sent something else.
async fn open(
    server: &ServerLink,
    page: Option<u64>,
    themes: &[ThemeFile],
) -> Result<(Socket, StateSnapshot), Unopened> {
    let page = page.map(|page| page.to_string());
    let themes: Vec<_> = themes
        .iter()
        .map(|file| file.digest().to_string())
        .collect();
    let themes = themes.join(",");
    let mut query = vec![("themes", themes.as_str())];
    query.extend(page.iter().map(|page| ("page", page.as_str())));
    let (send, mut receive) = ws::open(&server.url(wire::STATE, &query), &server.target).await?;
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
    waiting: VecDeque<Change>,
    /// How many of them went over the connection there is.
    sent: usize,
    /// The page's settings, if they changed since the change under way.
    latest: Option<String>,
    /// The page's settings as the server last had them, while it doesn't
    /// have the latest.
    saved: Option<String>,
    /// How many changes of the settings came, ever.
    settings: u64,
    /// How many of those had come when it last had them all saved.
    saved_settings: Arc<AtomicU64>,
    /// Who waits until [`Self::is_empty`].
    waiters: Vec<oneshot::Sender<()>>,
    /// The custom theme files the page has.
    themes: Vec<ThemeFile>,
    /// The panels the page has.
    panels: Vec<PanelFolder>,
    /// Why settings, then why anything else, isn't saved.
    problems: [Option<String>; 2],
}

impl Outbox {
    fn take(&mut self, queued: Queued) {
        match queued {
            Queued::Change(change) => self.add(change),
            Queued::Synced(waiter) => self.waiters.push(waiter),
        }
    }

    /// Says what the server saved, and tells those that wait if it has
    /// answered all.
    fn tell_synced(&mut self) {
        if let (Some(settings), None) = (self.settled(), &self.problems[0]) {
            self.saved_settings.store(settings, Ordering::Relaxed);
        }
        if self.is_empty() {
            for waiter in self.waiters.drain(..) {
                let _ = waiter.send(());
            }
        }
    }

    /// There is no connection: themes aren't kept for the next one. Whoever
    /// waits for one hears so ([`LOST`]).
    fn lose_themes(&mut self) {
        self.waiting
            .retain(|change| !matches!(change.write, StateWrite::Theme { .. }));
    }

    fn add(&mut self, change: impl Into<Change>) {
        let Change { write, answer } = change.into();
        match write {
            StateWrite::Settings { was, text, .. } => {
                self.settings += 1;
                self.saved = self.saved.take().or(was);
                self.latest = Some(text);
            }
            StateWrite::Sql { .. } | StateWrite::Theme { .. } => {
                self.waiting.push_back(Change { write, answer });
            }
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
        if !self.settings_wait() {
            let settings = self.latest.take().map(|text| StateWrite::Settings {
                was: self.saved.clone(),
                text,
                number: self.settings,
            });
            self.waiting.extend(settings.map(Change::from));
        }
        self.waiting.get(self.sent).map(|change| &change.write)
    }

    /// How many changes of the settings came, if the server answered all.
    fn settled(&self) -> Option<u64> {
        (!self.settings_wait() && self.latest.is_none()).then_some(self.settings)
    }

    /// How long the themes it sends take over the slowest link ([`SLOWEST`]).
    fn themes_on_the_way(&self) -> Duration {
        let bytes = self.waiting.iter().map(|change| match &change.write {
            StateWrite::Theme { text } => text.len(),
            StateWrite::Sql { .. } | StateWrite::Settings { .. } => 0,
        });
        let millis = bytes.sum::<usize>() / SLOWEST;
        Duration::from_millis(u64::try_from(millis).unwrap_or(u64::MAX))
    }

    /// Whether a change of the settings is under way.
    fn settings_wait(&self) -> bool {
        let mut waiting = self.waiting.iter();
        waiting.any(|change| matches!(change.write, StateWrite::Settings { .. }))
    }

    fn is_empty(&self) -> bool {
        self.waiting.is_empty() && self.latest.is_none()
    }

    /// The server is done with the oldest write, and `unsaved` says why if
    /// it didn't save it. Returns what to tell the page, if that is new.
    fn answered(&mut self, unsaved: Option<String>) -> Option<SharedNews> {
        let before = self.problem().cloned();
        let Change { write, answer } = self.waiting.pop_front()?;
        self.sent = self.sent.saturating_sub(1);
        let kind = match write {
            StateWrite::Settings { text, .. } => {
                if unsaved.is_none() {
                    self.saved = self.latest.is_some().then_some(text);
                }
                0
            }
            StateWrite::Sql { .. } => 1,
            StateWrite::Theme { .. } => {
                if let Some(answer) = answer {
                    let _ = answer.send(unsaved.map_or(Ok(()), Err));
                }
                return None;
            }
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
    Write(Option<Queued>),
    /// The server said something.
    News(StateNews),
    /// The database again, which only a server from before 0.27 sends to a
    /// page that has it.
    Database,
    /// The connection went, or went silent, or the server said something
    /// that doesn't read: why.
    Gone(Option<String>),
}

/// Sends each change in `writes` over `socket`, in order, until no writer
/// is left and the server applied them all, and passes on to `tell` what
/// the server says. Once the connection goes it opens another. The changes
/// the server never answered go again first, but for themes: a change sets a row or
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
    mut outbox: Outbox,
    mut writes: mpsc::UnboundedReceiver<Queued>,
    tell: mpsc::UnboundedSender<SharedNews>,
) -> Result<(), Unopened> {
    let page = socket.page;
    let mut socket = Some(socket);
    let mut writers_left = true;
    while writers_left || !outbox.is_empty() {
        if socket.is_none() {
            outbox.lose_themes();
        }
        // A server that answers nothing has no news either.
        if socket.is_none() && (page.is_some() || !outbox.is_empty()) {
            // A network that goes dark again closes nothing.
            let resumed = within(
                CONNECT_TIMEOUT,
                Box::pin(open(server, page, &outbox.themes)),
            )
            .await;
            // What changed meanwhile was for the connection that went.
            while let Some(Some(queued)) = writes.next().now_or_never() {
                outbox.take(queued);
            }
            match resumed.unwrap_or_else(|_| Err(Unopened::Away("no answer".to_owned()))) {
                Ok((opened, _)) => {
                    outbox.sent = 0;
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
                        Ok(Some(queued)) => outbox.take(queued),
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
        outbox.tell_synced();
        if !writers_left && outbox.is_empty() {
            break;
        }
        let news = async {
            let owes = !outbox.waiting.is_empty();
            let wait = ANSWER_WAIT + outbox.themes_on_the_way();
            match &mut socket {
                Some(socket) => socket.hear(owes.then_some(wait)).await,
                None => future::pending().await,
            }
        };
        let next = tokio::select! {
            write = writes.next(), if writers_left => Next::Write(write),
            news = news => news,
        };
        match next {
            Next::Write(None) => writers_left = false,
            Next::Write(Some(queued)) => outbox.take(queued),
            Next::News(news) => heard(news, &mut outbox, &tell),
            Next::Database => {}
            Next::Gone(garbled) => {
                if let Some(why) = garbled {
                    let _ = tell.unbounded_send(SharedNews::Garbled(why));
                }
                socket = None;
            }
        }
    }
    if let Some(mut socket) = socket {
        // The server closes once it applied what came before.
        socket.send.close().await;
        while socket.receive.recv().await.is_some() {}
    }
    Ok(())
}

/// Takes in what the server said, and passes on to `tell` what the page has
/// to know of it.
fn heard(news: StateNews, outbox: &mut Outbox, tell: &mpsc::UnboundedSender<SharedNews>) {
    let news = match news {
        StateNews::Answer {
            unsaved: Some(why),
            refused: true,
        } => {
            let _ = tell.unbounded_send(SharedNews::Refused(why));
            // The page is done with it, as with a saved one.
            outbox.answered(None)
        }
        StateNews::Answer { unsaved, .. } => outbox.answered(unsaved),
        // Else it lacks a change of the page's. The server sends it again
        // after that.
        StateNews::Settings { text } => outbox.saved.is_none().then_some(SharedNews::Settings {
            text,
            writes: outbox.settings,
        }),
        StateNews::Theme { file } => {
            outbox.themes.retain(|had| had.name != file.name);
            outbox.themes.push(file);
            Some(SharedNews::Themes(outbox.themes.clone()))
        }
        StateNews::ThemesLeft { names } => {
            let had = outbox.themes.len();
            outbox.themes.retain(|file| names.contains(&file.name));
            // It may be only that one was edited.
            (outbox.themes.len() < had).then(|| SharedNews::Themes(outbox.themes.clone()))
        }
        StateNews::Panels { panels } => (outbox.panels != panels).then(|| {
            outbox.panels.clone_from(&panels);
            SharedNews::Panels(panels)
        }),
        StateNews::Unknown => None,
    };
    if let Some(news) = news {
        let _ = tell.unbounded_send(news);
    }
}

#[cfg(test)]
pub(super) mod tests {
    use futures::{SinkExt as _, StreamExt as _};
    use tokio::net::{TcpListener, TcpStream};
    use tokio_tungstenite::{
        accept_hdr_async,
        tungstenite::{
            handshake::server::{Request, Response},
            http::header::SEC_WEBSOCKET_PROTOCOL,
            Message,
        },
        WebSocketStream,
    };

    use super::{on_io, with_changes, Outbox, ServerTarget, SharedNews, StateWrite, LOST};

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

    /// Takes a page's WebSocket at `listener` and sends it `messages`.
    pub(in crate::server) async fn accept(
        listener: &TcpListener,
        messages: impl IntoIterator<Item = Message>,
    ) -> WebSocketStream<TcpStream> {
        let (stream, _) = listener.accept().await.expect("a page connects");
        #[expect(clippy::result_large_err, reason = "tungstenite's own callback")]
        let name_token = |request: &Request, mut response: Response| {
            let offered = request.headers()[SEC_WEBSOCKET_PROTOCOL].to_str();
            let token = offered.expect("a token").split(',').next();
            let token = token.expect("a token").parse().expect("a header");
            response.headers_mut().insert(SEC_WEBSOCKET_PROTOCOL, token);
            Ok(response)
        };
        let mut socket = accept_hdr_async(stream, name_token)
            .await
            .expect("a WebSocket");
        for message in messages {
            socket.send(message).await.expect("the page listens");
        }
        socket
    }

    /// A page and its server may be of two versions. The page passes over
    /// news it doesn't know, and can tell that a server takes no theme.
    /// News it knows that doesn't read has it connect again. A theme whose
    /// answer went with the connection fails rather than wait.
    #[test]
    fn a_server_of_another_version_is_understood_or_left_alone() {
        let state = |folder: &str| {
            let settings = r#"{"type": "text", "text": ""}"#;
            let snapshot =
                format!(r#"{{"settings": {settings}, "themes": [], "page": 1{folder}}}"#);
            Message::text(snapshot)
        };
        let page = async move {
            let listener = TcpListener::bind("127.0.0.1:0").await.expect("a port");
            let address = listener.local_addr().expect("its address");
            let target = ServerTarget::new(format!("http://{address}"), "token", "1.0.0");
            let old = [
                state(""),
                Message::binary(Vec::new()),
                Message::text(r#"{"type": "from_later", "text": 1}"#),
                Message::text(r#"{"type": "settings", "text": "size = 1"}"#),
            ];
            let (mut old, shared) = tokio::join!(accept(&listener, old), target.open_state());
            let mut shared = shared.expect("the state loads");
            assert_eq!(shared.themes_folder, None);
            let settings = SharedNews::Settings {
                text: "size = 1".to_owned(),
                writes: 0,
            };
            assert_eq!(shared.news.next().await, Some(settings));

            let broken = Message::text(r#"{"type": "settings"}"#);
            old.send(broken).await.expect("the page listens");
            let news = shared.news.next().await;
            assert!(matches!(news, Some(SharedNews::Garbled(_))), "{news:?}");
            let mut new = accept(&listener, [state(r#", "themes_folder": "/themes""#)]).await;
            let adding = shared.writer.add_theme("{}".to_owned());
            let sent = new.next().await.expect("a message").expect("the theme");
            assert_eq!(sent, Message::text(r#"{"type":"theme","text":"{}"}"#));
            drop(new);
            assert_eq!(adding.await, Err(LOST.to_owned()));
        };
        futures::executor::block_on(on_io(page)).expect("the page's own task");
    }
}
