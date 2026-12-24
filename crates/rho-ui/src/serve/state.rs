//! `wire::STATE`: shares the desktop app's settings file and state database
//! on this machine with the page, which loads them as they are and sends
//! each change back. An open desktop app and an open page are then as two
//! desktop apps: each loads at start and writes row by row, or setting by
//! setting, and the last write to one wins. A page also hears of the
//! settings and the custom themes that others change, and adds themes.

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
use rho_ui_core::server::{
    settings::{trust_lines, turns_trust_off, with_changes, without_late_trust, without_trust},
    wire::{SettingsFile, StateNews, StateSnapshot, StateWrite, ThemeFile},
};
use rusqlite::Connection;
use serde::Deserialize;

use crate::{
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
const LOOK: std::time::Duration = std::time::Duration::from_secs(1);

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
    trust: Trust,
}

/// Trust in projects' hooks, as last seen in the settings file.
#[derive(Default)]
struct Trust {
    /// The file's lines that say who trusts ([`trust_lines`]).
    lines: String,
    /// How often some of it was turned off. While a page is connected, the
    /// file is looked at every second and as a page writes it, so on and off
    /// by another app in between goes unseen. With none connected nobody
    /// looks, but a page that comes back turns none on late (`Outbox::come_late`).
    offs: u64,
}

impl Trust {
    /// The file is now `text`. Returns whether some was turned off since.
    fn see(&mut self, text: &str) -> bool {
        let lines = trust_lines(text);
        let off = turns_trust_off(&self.lines, &lines);
        self.offs += u64::from(off);
        self.lines = lines;
        off
    }

    /// [`Self::offs`] but `page`'s own.
    fn offs_by_others(&self, page: &Page) -> u64 {
        self.offs - page.own_offs
    }
}

#[derive(Default)]
struct Page {
    /// The connection it has now. One that this replaced may still have
    /// writes on the way, older than the page's last.
    connection: u64,
    /// The number of its last change of the settings that was saved.
    saved: u64,
    /// How many of [`Trust::offs`] were its own.
    own_offs: u64,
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

    /// The page connected as `joined`, unless it has connected again since,
    /// and the trust there is.
    fn current(&mut self, joined: Joined) -> Option<(&mut Page, &mut Trust)> {
        self.opened
            .get_mut(&joined.page)
            .filter(|page| page.connection == joined.connection)
            .map(|page| (page, &mut self.trust))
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
    /// Opens this user's state database, as the desktop app finds it, and
    /// finds the settings file. `pages` are those that opened it before.
    ///
    /// # Errors
    ///
    /// Says why if there is no state folder, or the database won't open.
    pub(super) fn open(pages: Arc<Mutex<Pages>>) -> Result<Self, String> {
        let path = StateDb::file().ok_or("there is no state folder (set HOME)")?;
        let connection = StateDb::connect(&path)
            .and_then(|connection| connection.busy_timeout(BUSY).map(|()| connection))
            .map_err(|error| format!("couldn't open {}: {error}", path.display()))?;
        Ok(Self {
            db: Mutex::new(connection),
            settings: Settings::file(),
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
    // Before the settings are read: one turned off in between counts as new.
    let Some((_, trust_offs)) = trust_now(shared, joined) else {
        return;
    };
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
        trust_offs,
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
                let Some(trust) = trust_now(shared, joined) else {
                    return;
                };
                if heard.tell_changes(shared, trust, socket).await.is_err() {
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
        let (mut wrote_settings, mut adds_theme) = (false, false);
        let applied = match serde_json::from_str(&text) {
            Ok(write) => {
                wrote_settings = matches!(write, StateWrite::Settings { .. });
                adds_theme = matches!(write, StateWrite::Theme { .. });
                if wrote_settings {
                    // It ignores what it was sent while this was on its way.
                    heard.settings = None;
                }
                // Held while it is applied, so the page's next connection
                // comes wholly before it or after, and so do the writes of
                // other pages.
                let mut pages = shared.pages.lock().expect("the pages' lock");
                let Some((page, trust)) = pages.current(joined) else {
                    return;
                };
                apply(shared, page, trust, unreadable.as_deref(), write)
            }
            Err(error) => Err(format!("couldn't read a change from the page: {error}")),
        };
        let unsaved = applied.err();
        if let Some(why) = &unsaved {
            super::say(why);
        }
        // Applied, or never will be: either way the page is done with it.
        if say(socket, &StateNews::Answer { unsaved }).await.is_err() {
            break;
        }
        // After the answer, which the page waits only so long for.
        if adds_theme && heard.tell_themes(socket).await.is_err() {
            break;
        }
        if wrote_settings {
            // Whatever it is: the page waits for what its change made of it.
            heard.trust_offs = None;
            let Some(trust) = trust_now(shared, joined) else {
                return;
            };
            if heard.confirm_trust(trust, socket).await.is_err() {
                break;
            }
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
    /// How often others turned trust off ([`trust_now`]).
    trust_offs: Option<u64>,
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

    /// Says what changed in the settings file and the themes folder, and
    /// what of trust ([`Self::confirm_trust`]).
    async fn tell_changes(
        &mut self,
        shared: &Shared,
        trust: (String, u64),
        socket: &mut WebSocket,
    ) -> Result<(), axum::Error> {
        self.confirm_trust(trust, socket).await?;
        if let Some(text) = changed_settings(shared, self.settings.as_deref()) {
            self.settings = Some(text.clone());
            say(socket, &StateNews::Settings { text }).await?;
        }
        self.tell_themes(socket).await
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

    /// Says what [`trust_now`] found, if any machine's Rho trusts, or
    /// someone else turned some off since.
    async fn confirm_trust(
        &mut self,
        (lines, trust_offs): (String, u64),
        socket: &mut WebSocket,
    ) -> Result<(), axum::Error> {
        if self.trust_offs.replace(trust_offs) != Some(trust_offs) || !lines.is_empty() {
            say(socket, &StateNews::HookTrust { lines, trust_offs }).await?;
        }
        Ok(())
    }
}

/// Looks at the settings file: which machines' Rho trusts projects' hooks
/// ([`Trust::lines`]), and how often anyone but the page connected as
/// `joined` turned some off. `None` once that page has connected again.
fn trust_now(shared: &Shared, joined: Joined) -> Option<(String, u64)> {
    let mut pages = shared.pages.lock().expect("the pages' lock");
    let (page, trust) = pages.current(joined)?;
    // One that is gone, empty or can't be read trusts none.
    match shared.settings.as_deref().map(settings::read) {
        Some(SettingsFile::Text { text }) => trust.see(&text),
        _ => trust.see(""),
    };
    Some((trust.lines.clone(), trust.offs_by_others(page)))
}

async fn say(socket: &mut WebSocket, news: &StateNews) -> Result<(), axum::Error> {
    let json = serde_json::to_string(news).expect("a StateNews is plain JSON");
    socket.send(Message::Text(json.into())).await
}

/// The settings file's text, unless it is `known` or can't be read. One
/// with nothing in it is about to be written, by an editor that empties it
/// first: a page would forget its machines, with their projects.
fn changed_settings(shared: &Shared, known: Option<&str>) -> Option<String> {
    match settings::read(shared.settings.as_ref()?) {
        SettingsFile::Text { text } if Some(text.as_str()) != known && !text.trim().is_empty() => {
            Some(text)
        }
        _ => None,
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
    trust: &mut Trust,
    unreadable: Option<&str>,
    write: StateWrite,
) -> Result<(), String> {
    match (write, &shared.settings) {
        (StateWrite::Sql { sql }, _) => shared
            .db
            .lock()
            .expect("the state's lock")
            .execute_batch(&sql)
            .map_err(|error| format!("couldn't save what it remembers: {error}")),
        (StateWrite::Theme { text }, _) => {
            let folder = themes::folder::path().ok_or(NO_FOLDER)?;
            themes::folder::served::add_checked(&folder, &text)
        }
        (StateWrite::Settings { .. }, None) => Err(NO_FOLDER.to_owned()),
        (
            StateWrite::Settings {
                was: Some(was),
                text,
                number,
                trust_offs,
            },
            Some(path),
        ) => {
            if number > page.saved {
                let mut now = String::new();
                settings::change(path, |file| {
                    trust.see(file);
                    let was = if trust_offs == trust.offs_by_others(page) {
                        was
                    } else {
                        without_late_trust(&was, &text)
                    };
                    now = with_changes(file, &was, &text);
                    now.clone()
                })?;
                page.saved = number;
                // Only what was saved: else a failed on would count as an
                // off by someone else at the next look.
                page.own_offs += u64::from(trust.see(&now));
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
        ) => match unreadable {
            Some(why) => Err(why.to_owned()),
            None => settings::write(path, &without_trust(&text)),
        },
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
