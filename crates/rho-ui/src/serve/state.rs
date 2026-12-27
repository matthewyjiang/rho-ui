//! `wire::STATE`: shares the desktop app's settings file and state database
//! on this machine with the page, which loads them as they are and sends
//! each change back. An open desktop app and an open page are then as two
//! desktop apps: each loads at start and writes row by row, or setting by
//! setting, and the last write to one wins. A page also hears of the
//! settings, the custom themes and the panels that others change, and adds
//! themes.

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Mutex},
};

use axum::{
    body::Bytes,
    extract::ws::{Message, WebSocket, WebSocketUpgrade},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use futures::{SinkExt as _, StreamExt as _};
use rho_ui_core::{
    panel::PanelFolder,
    server::{
        settings::{changes_linked, with_changes},
        wire::{SettingsFile, StateNews, StateSnapshot, StateWrite, ThemeFile},
    },
};
use rusqlite::Connection;
use serde::Deserialize;

use crate::{
    machines::{ClientId, KnownDaemons},
    panels,
    settings::{self, Settings, NO_FOLDER},
    store::{self, StateDb},
    themes,
};

/// How long a write waits for the desktop app's to the same database to
/// finish: a write and its checkpoint take about 10 ms (`store.rs`), so
/// this only stops one held up for good.
const BUSY: std::time::Duration = std::time::Duration::from_secs(1);

/// How often a page's connection looks whether another page, the desktop
/// app or an editor changed the settings file or the custom themes.
pub(super) const LOOK: std::time::Duration = std::time::Duration::from_secs(1);

/// The state this machine's rho-ui keeps, as the server shares it.
pub(crate) struct Shared {
    db: Mutex<Connection>,
    /// The settings file, if there is a config folder.
    settings: Option<PathBuf>,
    pages: Arc<Mutex<Pages>>,
}

/// Every page that opened the state, by number. One is kept once it
/// closes, as it may come back, also after a restart into an update that
/// failed: a number given twice would take one page for another.
#[derive(Default)]
pub(super) struct Pages {
    /// The number the last page or connection got.
    last: u64,
    opened: HashMap<u64, Page>,
}

#[derive(Default)]
struct Page {
    /// The connection it has now. One that this replaced may still have
    /// writes on the way, older than the page's last.
    connection: u64,
    /// The number of its last change of the settings that was saved.
    saved: u64,
}

impl Pages {
    /// Numbers a new connection of `page`, or of a new page, in place of the
    /// page's last.
    fn join(&mut self, page: Option<u64>) -> Joined {
        self.last += 1;
        let connection = self.last;
        let page = page.unwrap_or(connection);
        self.opened.entry(page).or_default().connection = connection;
        Joined { page, connection }
    }

    /// The page connected as `joined`, unless it has connected again since.
    fn current(&mut self, joined: Joined) -> Option<&mut Page> {
        self.opened
            .get_mut(&joined.page)
            .filter(|page| page.connection == joined.connection)
    }
}

/// A page's connection.
#[derive(Clone, Copy)]
struct Joined {
    /// The number of the page's first connection.
    page: u64,
    connection: u64,
}

impl Joined {
    /// Whether the page had the state already.
    fn came_back(self) -> bool {
        self.page != self.connection
    }
}

/// What a page opens `wire::STATE` with.
#[derive(Clone, Deserialize)]
pub(crate) struct Resumed {
    /// The page's number, if it comes back.
    page: Option<u64>,
    /// The digests of the theme files it has, with commas between. One of
    /// 0.27 or older says none: it connects again at news it doesn't know,
    /// as [`StateNews::Theme`].
    themes: Option<String>,
}

impl Shared {
    /// The settings file, if there is a config folder.
    pub(super) fn settings(&self) -> Option<&std::path::Path> {
        self.settings.as_deref()
    }

    /// The panels folder, beside the settings file.
    pub(super) fn panels(&self) -> Option<PathBuf> {
        Some(self.settings.as_ref()?.with_file_name(panels::folder::NAME))
    }

    /// This computer's client id, which the desktop app pairs with too.
    ///
    /// # Errors
    ///
    /// Says why the state database didn't give or take one.
    pub(super) fn client_id(&self) -> Result<rho_ui_core::DeviceClientId, String> {
        ClientId::of_install(&self.db.lock().expect("the state's lock"))
            .map_err(|error| format!("couldn't read this computer's client id: {error}"))
    }

    /// The daemon each machine's hello last named, as the desktop app and
    /// the pages note it.
    pub(super) fn known_daemons(&self) -> Vec<(rho_ui_core::MachineId, rho_ui_core::DaemonId)> {
        KnownDaemons::kept(&self.db.lock().expect("the state's lock"))
    }

    /// Opens this user's state database, as the desktop app finds it, and
    /// finds the settings file. `pages` are those that opened it before.
    ///
    /// # Errors
    ///
    /// Says why if there is no state folder, or the database won't open.
    pub(super) fn open(pages: Arc<Mutex<Pages>>) -> Result<Self, String> {
        let path = StateDb::file().ok_or("there is no state folder (set HOME)")?;
        Self::at(&path, Settings::file(), pages)
    }

    /// [`Self::open`] with the database at `path` and the settings file at
    /// `settings`.
    pub(super) fn at(
        path: &std::path::Path,
        settings: Option<PathBuf>,
        pages: Arc<Mutex<Pages>>,
    ) -> Result<Self, String> {
        let connection = StateDb::connect(path)
            .and_then(|connection| connection.busy_timeout(BUSY).map(|()| connection))
            .map_err(|error| format!("couldn't open {}: {error}", path.display()))?;
        Ok(Self {
            db: Mutex::new(connection),
            settings,
            pages,
        })
    }
}

/// Sends the state, then applies what the page writes, until it closes;
/// if the state couldn't be opened, refuses with why.
pub(crate) fn open(
    shared: &Result<Arc<Shared>, String>,
    resumed: &Resumed,
    upgrade: WebSocketUpgrade,
) -> Response {
    match shared {
        Ok(shared) => {
            let shared = Arc::clone(shared);
            let resumed = resumed.clone();
            upgrade.on_upgrade(move |socket| share(shared, resumed, socket))
        }
        Err(why) => (
            StatusCode::SERVICE_UNAVAILABLE,
            format!("rho-ui serve: {why}"),
        )
            .into_response(),
    }
}

async fn share(shared: Arc<Shared>, resumed: Resumed, mut socket: WebSocket) {
    // First, so the settings sent below have the old connection's writes.
    let joined = shared
        .pages
        .lock()
        .expect("the pages' lock")
        .join(resumed.page);
    serve(&shared, joined, resumed, &mut socket).await;
}

/// [`share`]s with the page connected as `joined`.
async fn serve(shared: &Arc<Shared>, joined: Joined, resumed: Resumed, socket: &mut WebSocket) {
    let settings = settings_file(shared);
    let unreadable = match &settings {
        SettingsFile::Unreadable { why } => Some(why.clone()),
        SettingsFile::Missing | SettingsFile::Text { .. } => None,
    };
    let (mut heard, themes) = Heard::opened(joined, resumed, &settings);
    let snapshot = serde_json::to_string(&StateSnapshot {
        settings,
        themes,
        page: Some(joined.page),
        themes_folder: themes::folder::path().map(|folder| folder.display().to_string()),
    })
    .expect("a StateSnapshot is plain JSON");
    if socket.send(Message::Text(snapshot.into())).await.is_err() {
        return;
    }
    if !joined.came_back() {
        let Some(image) = database(Arc::clone(shared)).await else {
            return;
        };
        if socket.send(Message::Binary(image.into())).await.is_err() {
            return;
        }
    }
    let mut look = tokio::time::interval(LOOK);
    look.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        let message = tokio::select! {
            message = socket.next() => message,
            _ = look.tick() => {
                if shared.pages.lock().expect("the pages' lock").current(joined).is_none() {
                    return;
                }
                if heard.tell_changes(shared, socket).await.is_err() {
                    break;
                }
                continue;
            }
        };
        let Some(Ok(message)) = message else {
            break;
        };
        let text = match message {
            Message::Text(text) => text,
            Message::Pong(_) => {
                heard.theme_on_the_way = false;
                if heard.tell_themes(socket).await.is_err() {
                    break;
                }
                continue;
            }
            _ => continue,
        };
        let mut adds_theme = false;
        let applied = match serde_json::from_str(&text) {
            Ok(write) => {
                adds_theme = matches!(write, StateWrite::Theme { .. });
                if matches!(write, StateWrite::Settings { .. }) {
                    // It ignores what it was sent while this was on its way.
                    heard.settings = None;
                }
                // Held while it is applied, so the page's next connection
                // comes wholly before it or after, and so do the writes of
                // other pages.
                let mut pages = shared.pages.lock().expect("the pages' lock");
                let Some(page) = pages.current(joined) else {
                    return;
                };
                apply(shared, page, unreadable.as_deref(), write)
            }
            Err(error) => Err(format!("couldn't read a change from the page: {error}").into()),
        };
        let refused = matches!(applied, Err(NotSaved::Refused));
        let unsaved = applied.err().map(|why| why.to_string());
        if let Some(why) = &unsaved {
            super::say(why);
        }
        // Applied, or never will be: either way the page is done with it.
        let answer = StateNews::Answer { unsaved, refused };
        if say(socket, &answer).await.is_err() {
            break;
        }
        // After the answer, which the page waits only so long for.
        if adds_theme && heard.tell_themes(socket).await.is_err() {
            break;
        }
    }
    // Everything the page sent before it closed is applied.
    let _ = socket.close().await;
}

fn settings_file(shared: &Shared) -> SettingsFile {
    match &shared.settings {
        Some(path) => settings::read(path),
        None => SettingsFile::Unreadable {
            why: NO_FOLDER.to_owned(),
        },
    }
}

/// The state database's image, unless it can't be read. Made on a blocking
/// thread, as it waits for the database and copies what the page needs of it.
async fn database(shared: Arc<Shared>) -> Option<Vec<u8>> {
    let image = tokio::task::spawn_blocking(move || {
        let mut db = shared.db.lock().expect("the state's lock");
        store::image(&mut db, &[])
    });
    match image.await {
        Ok(Ok(image)) => Some(image),
        Ok(Err(error)) => {
            super::say(format_args!("couldn't read the state database: {error}"));
            None
        }
        // It panicked, which said why, or the server is ending.
        Err(_) => None,
    }
}

/// What a page has, as far as it was told; `None` is told again.
#[derive(Default)]
struct Heard {
    /// The settings file's text.
    settings: Option<String>,
    /// The theme files' digests, but `None` is never told ([`Resumed::themes`]).
    themes: Option<Vec<u64>>,
    /// Whether the last theme sent has yet to arrive.
    theme_on_the_way: bool,
    /// Whether some it has are gone or changed, and it wasn't told.
    themes_left: bool,
    /// The panels, once it was told of them.
    panels: Option<Vec<PanelFolder>>,
}

impl Heard {
    /// What a page has once it opened with `settings`, and the theme files
    /// to send it with them. One that came back may have missed a change.
    fn opened(joined: Joined, resumed: Resumed, settings: &SettingsFile) -> (Self, Vec<ThemeFile>) {
        let mut heard = Self {
            themes: resumed.themes.map(|digests| {
                let digests = digests.split(',').map(str::parse);
                digests.filter_map(Result::ok).collect()
            }),
            ..Self::default()
        };
        if joined.came_back() {
            return (heard, Vec::new());
        }
        if let SettingsFile::Text { text } = settings {
            heard.settings = Some(text.clone());
        }
        let mut themes = themes::folder::served::files();
        match &mut heard.themes {
            Some(known) => *known = themes.iter().map(ThemeFile::digest).collect(),
            // It would read one that can't be read as empty.
            None => themes.retain(|file| file.unreadable.is_none()),
        }
        (heard, themes)
    }

    /// Says what changed in the settings file and the themes folder.
    async fn tell_changes(
        &mut self,
        shared: &Shared,
        socket: &mut WebSocket,
    ) -> Result<(), axum::Error> {
        if let Some(text) = self.changed_settings(shared) {
            self.settings = Some(text.clone());
            say(socket, &StateNews::Settings { text }).await?;
        }
        // What can't be listed now may be there still.
        let panels = shared
            .panels()
            .and_then(|at| Some((panels::folder::read(&at).ok()?, at)));
        if let Some((panels, at)) = panels.filter(|(now, _)| self.panels.as_ref() != Some(now)) {
            panels::editor::write(&at, &panels);
            self.panels = Some(panels.clone());
            say(socket, &StateNews::Panels { panels }).await?;
        }
        self.tell_themes(socket).await
    }

    /// The settings file's text, unless the page has it or it can't be read.
    /// A blank one says nothing: an editor may empty the file just before it
    /// writes it, and rho-ui leaves none so.
    fn changed_settings(&self, shared: &Shared) -> Option<String> {
        let SettingsFile::Text { text } = settings::read(shared.settings.as_ref()?) else {
            return None;
        };
        let is_news = !text.trim().is_empty() && Some(&text) != self.settings.as_ref();
        is_news.then_some(text)
    }

    /// Says the smallest custom theme the page lacks. The next follows once
    /// the page's browser has it, as its answer to a ping says: anything else
    /// to say then waits for one theme at most, and one too large for the
    /// link holds up none before it. Then says if some are gone, so that a
    /// renamed one is never missing.
    async fn tell_themes(&mut self, socket: &mut WebSocket) -> Result<(), axum::Error> {
        let Some(known) = self.themes.as_mut().filter(|_| !self.theme_on_the_way) else {
            return Ok(());
        };
        let files = themes::folder::served::files();
        let digests: Vec<u64> = files.iter().map(ThemeFile::digest).collect();
        let told = known.len();
        known.retain(|digest| digests.contains(digest));
        self.themes_left |= known.len() < told;
        let lacks = files.iter().zip(digests);
        let lacks = lacks.filter(|(_, digest)| !known.contains(digest));
        if let Some((file, digest)) = lacks.min_by_key(|(file, _)| file.text.len()) {
            known.push(digest);
            self.theme_on_the_way = true;
            let file = file.clone();
            say(socket, &StateNews::Theme { file }).await?;
            socket.send(Message::Ping(Bytes::new())).await?;
        } else if std::mem::take(&mut self.themes_left) {
            let names = files.into_iter().map(|file| file.name).collect();
            say(socket, &StateNews::ThemesLeft { names }).await?;
        }
        Ok(())
    }
}

async fn say(socket: &mut WebSocket, news: &StateNews) -> Result<(), axum::Error> {
    let json = serde_json::to_string(news).expect("a StateNews is plain JSON");
    socket.send(Message::Text(json.into())).await
}

/// Why a page's change isn't saved.
#[derive(Debug)]
enum NotSaved {
    /// It never is: only the server lists, moves and removes linked
    /// machines ([`changes_linked`]).
    Refused,
    /// It couldn't be.
    Failed(String),
}

impl std::fmt::Display for NotSaved {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Refused => "A linked machine was moved or removed meanwhile.",
            Self::Failed(why) => why,
        })
    }
}

impl From<String> for NotSaved {
    fn from(why: String) -> Self {
        Self::Failed(why)
    }
}

impl From<&str> for NotSaved {
    fn from(why: &str) -> Self {
        Self::Failed(why.to_owned())
    }
}

/// Applies `write` of `page`. The settings file was `unreadable` when that
/// opened, if it says why.
///
/// # Errors
///
/// Says why it couldn't be saved.
fn apply(
    shared: &Shared,
    page: &mut Page,
    unreadable: Option<&str>,
    write: StateWrite,
) -> Result<(), NotSaved> {
    match (write, &shared.settings) {
        (StateWrite::Sql { sql }, _) => shared
            .db
            .lock()
            .expect("the state's lock")
            .execute_batch(&sql)
            .map_err(|error| format!("couldn't save what it remembers: {error}").into()),
        (StateWrite::Theme { text }, _) => {
            let folder = themes::folder::path().ok_or(NO_FOLDER)?;
            Ok(themes::folder::served::add_checked(&folder, &text)?)
        }
        (StateWrite::Settings { .. }, None) => Err(NO_FOLDER.into()),
        (
            StateWrite::Settings {
                was: Some(was),
                text,
                number,
            },
            Some(path),
        ) => {
            if number > page.saved {
                let mut refused = false;
                settings::change(path, |file| {
                    refused = changes_linked(file, &was, &text);
                    if refused {
                        file.to_owned()
                    } else {
                        with_changes(file, &was, &text)
                    }
                })?;
                page.saved = number;
                if refused {
                    return Err(NotSaved::Refused);
                }
            }
            Ok(())
        }
        // A page from before 0.27 writes the whole file, which holds none of
        // one it couldn't read.
        (
            StateWrite::Settings {
                was: None, text, ..
            },
            Some(path),
        ) => {
            if let Some(why) = unreadable {
                return Err(why.into());
            }
            let mut refused = false;
            settings::change(path, |file| {
                refused = changes_linked(file, file, &text);
                if refused {
                    file.to_owned()
                } else {
                    text.clone()
                }
            })?;
            if refused {
                return Err(NotSaved::Refused);
            }
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use super::*;

    /// A tripwire: the page's image starts at once.
    const HANG: std::time::Duration = std::time::Duration::from_secs(30);

    /// A page that waits for the state database, as others open or write,
    /// leaves the thread it runs on to everyone else's sockets.
    #[test]
    fn a_page_waiting_for_the_database_holds_up_no_other() {
        let dir = tempfile::tempdir().expect("a temporary directory");
        let connection = StateDb::connect(&dir.path().join("state.sqlite3"));
        let shared = Arc::new(Shared {
            db: Mutex::new(connection.expect("the database opens")),
            settings: None,
            pages: Arc::default(),
        });
        let busy = shared.db.lock().expect("the state's lock");
        let (went_on, waited) = mpsc::channel();
        let server = std::thread::spawn({
            let shared = Arc::clone(&shared);
            move || {
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .build()
                    .expect("a runtime of one thread");
                // `join!` asks the page first, then the other.
                runtime.block_on(async {
                    let other = async { went_on.send(()).expect("the test waits") };
                    tokio::join!(biased; database(shared), other).0
                })
            }
        });
        waited
            .recv_timeout(HANG)
            .expect("another task runs while the page waits for the database");
        drop(busy);
        let image = server.join().expect("the server's thread ends");
        assert!(image.is_some_and(|image| StateDb::from_image(&image).is_ok()));
    }
}
