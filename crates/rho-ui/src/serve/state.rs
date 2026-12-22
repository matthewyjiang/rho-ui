//! `wire::STATE`: shares the desktop app's settings file and state database
//! on this machine with the page, which loads them as they are and sends
//! each change back. An open desktop app and an open page are then as two
//! desktop apps: each loads at start and writes row by row, or setting by
//! setting, and the last write to one wins. A page also hears of the
//! settings that others change.

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Mutex},
};

use axum::{
    extract::ws::{Message, WebSocket, WebSocketUpgrade},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use futures::{SinkExt as _, StreamExt as _};
use rho_ui_core::server::{
    settings::{trust_lines, without_trust},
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
/// app or an editor changed the settings file.
const LOOK: std::time::Duration = std::time::Duration::from_secs(1);

/// The state this machine's rho-ui keeps, as the server shares it.
pub(crate) struct Shared {
    db: Mutex<Connection>,
    /// The settings file, if there is a config folder.
    settings: Option<PathBuf>,
    pages: Mutex<Pages>,
}

/// Every page that opened the state, by number. One is kept once it
/// closes, as it may come back.
#[derive(Default)]
struct Pages {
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
#[derive(Deserialize)]
pub(crate) struct Resumed {
    /// The page's number, if it comes back.
    page: Option<u64>,
}

impl Shared {
    /// Opens this user's state database, as the desktop app finds it, and
    /// finds the settings file.
    ///
    /// # Errors
    ///
    /// Says why if there is no state folder, or the database won't open.
    pub(crate) fn open() -> Result<Self, String> {
        let path = StateDb::file().ok_or("there is no state folder (set HOME)")?;
        let connection = StateDb::connect(&path)
            .and_then(|connection| connection.busy_timeout(BUSY).map(|()| connection))
            .map_err(|error| format!("couldn't open {}: {error}", path.display()))?;
        Ok(Self {
            db: Mutex::new(connection),
            settings: Settings::file(),
            pages: Mutex::default(),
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
            let page = resumed.page;
            upgrade.on_upgrade(move |socket| share(shared, page, socket))
        }
        Err(why) => (
            StatusCode::SERVICE_UNAVAILABLE,
            format!("rho-ui serve: {why}"),
        )
            .into_response(),
    }
}

async fn share(shared: Arc<Shared>, page: Option<u64>, mut socket: WebSocket) {
    // First, so the settings sent below have the old connection's writes.
    let joined = shared.pages.lock().expect("the pages' lock").join(page);
    serve(&shared, joined, &mut socket).await;
}

/// [`share`]s with the page connected as `joined`.
#[expect(
    clippy::print_stderr,
    reason = "a server says what went wrong on its terminal"
)]
async fn serve(shared: &Shared, joined: Joined, socket: &mut WebSocket) {
    let settings = match &shared.settings {
        Some(path) => settings::read(path),
        None => SettingsFile::Unreadable {
            why: NO_FOLDER.to_owned(),
        },
    };
    let unreadable = match &settings {
        SettingsFile::Unreadable { why } => Some(why.clone()),
        SettingsFile::Missing | SettingsFile::Text { .. } => None,
    };
    // The text the page has. One that came back may have missed a change.
    let mut known = match &settings {
        SettingsFile::Text { text } if !joined.came_back() => Some(text.clone()),
        _ => None,
    };
    let themes = if joined.came_back() {
        Vec::new()
    } else {
        theme_files()
    };
    let snapshot = serde_json::to_string(&StateSnapshot {
        settings,
        themes,
        page: Some(joined.page),
    })
    .expect("a StateSnapshot is plain JSON");
    if socket.send(Message::Text(snapshot.into())).await.is_err() {
        return;
    }
    if !joined.came_back() {
        let image = store::image(
            &mut shared.db.lock().expect("the state's lock"),
            store::WITHOUT_UNSENT,
        );
        let image = match image {
            Ok(image) => image,
            Err(error) => {
                eprintln!("rho-ui serve: couldn't read the state database: {error}");
                return;
            }
        };
        if socket.send(Message::Binary(image.into())).await.is_err() {
            return;
        }
    }
    let mut look = tokio::time::interval(LOOK);
    look.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    // What the snapshot said, so that one turned off since is said too.
    let mut trusted = true;
    loop {
        let message = tokio::select! {
            message = socket.next() => message,
            _ = look.tick() => {
                if shared.pages.lock().expect("the pages' lock").current(joined).is_none() {
                    return;
                }
                if tell_changes(shared, &mut known, &mut trusted, socket).await.is_err() {
                    break;
                }
                continue;
            }
        };
        let Some(Ok(message)) = message else {
            break;
        };
        let Message::Text(text) = message else {
            continue;
        };
        let mut wrote_settings = false;
        let applied = match serde_json::from_str(&text) {
            Ok(write) => {
                wrote_settings = matches!(write, StateWrite::Settings { .. });
                if wrote_settings {
                    // It ignores what it was sent while this was on its way.
                    known = None;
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
            Err(error) => Err(format!("couldn't read a change from the page: {error}")),
        };
        let unsaved = applied.err();
        if let Some(why) = &unsaved {
            eprintln!("rho-ui serve: {why}");
        }
        // Applied, or never will be: either way the page is done with it.
        if say(socket, &StateNews::Answer { unsaved }).await.is_err() {
            break;
        }
        if wrote_settings {
            // Whatever it is: the page waits for what its change made of it.
            trusted = true;
            if confirm_trust(shared, &mut trusted, socket).await.is_err() {
                break;
            }
        }
    }
    // Everything the page sent before it closed is applied.
    let _ = socket.close().await;
}

/// The user's theme files. One that can't be read is left out: the page has
/// no last version of it to keep.
fn theme_files() -> Vec<ThemeFile> {
    themes::folder::path()
        .map_or_default(|folder| themes::folder::read(&folder))
        .into_iter()
        .filter_map(|file| {
            Some(ThemeFile {
                name: file.name,
                text: file.text.ok()?,
            })
        })
        .collect()
}

/// Says what the settings file has now, but for what the page has
/// (`known`), and what of trust ([`confirm_trust`]).
async fn tell_changes(
    shared: &Shared,
    known: &mut Option<String>,
    trusted: &mut bool,
    socket: &mut WebSocket,
) -> Result<(), axum::Error> {
    confirm_trust(shared, trusted, socket).await?;
    if let Some(text) = changed_settings(shared, known.as_deref()) {
        *known = Some(text.clone());
        say(socket, &StateNews::Settings { text }).await?;
    }
    Ok(())
}

/// Says which machines' Rho trusts projects' hooks by the settings file as
/// it is now, if any does, or did when last said (`trusted`). A file that
/// is gone, empty or can't be read trusts none.
async fn confirm_trust(
    shared: &Shared,
    trusted: &mut bool,
    socket: &mut WebSocket,
) -> Result<(), axum::Error> {
    let lines = match shared.settings.as_deref().map(settings::read) {
        Some(SettingsFile::Text { text }) => trust_lines(&text),
        _ => String::new(),
    };
    let before = std::mem::replace(trusted, !lines.is_empty());
    if before || *trusted {
        say(socket, &StateNews::HookTrust { lines }).await?;
    }
    Ok(())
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
        (StateWrite::Settings { .. }, None) => Err(NO_FOLDER.to_owned()),
        (
            StateWrite::Settings {
                was: Some(was),
                text,
                number,
            },
            Some(path),
        ) => {
            if number > page.saved {
                settings::write_changes(path, &was, &text)?;
                page.saved = number;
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
