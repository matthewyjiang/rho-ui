//! `wire::STATE`: shares the desktop app's settings file and state database
//! on this machine with the page, which loads them as they are and sends
//! each change back. An open desktop app and an open page are then as two
//! desktop apps: each loads at start and writes row by row, and the last
//! write to a row wins.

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
use rho_ui_core::server::wire::{SettingsFile, StateSnapshot, StateWrite, ThemeFile};
use rusqlite::Connection;
use serde::Deserialize;

use crate::{
    settings::{self, Settings},
    store::{self, StateDb},
    themes,
};

/// How long a write waits for the desktop app's to the same database to
/// finish: a write and its checkpoint take about 10 ms (`store.rs`), so
/// this only stops one held up for good.
const BUSY: std::time::Duration = std::time::Duration::from_secs(1);

/// The state this machine's rho-ui keeps, as the server shares it.
pub(crate) struct Shared {
    db: Mutex<Connection>,
    /// The settings file, if there is a config folder.
    settings: Option<PathBuf>,
    pages: Mutex<Pages>,
}

/// The connection each open page has now. One a page's next connection
/// replaced may still have writes on the way, older than the page's last.
#[derive(Default)]
struct Pages {
    /// The number the last page or connection got.
    last: u64,
    current: HashMap<u64, u64>,
}

impl Pages {
    /// Numbers a new connection of `page`, or of a new page, in place of the
    /// page's last.
    fn join(&mut self, page: Option<u64>) -> Joined {
        self.last += 1;
        let connection = self.last;
        let page = page.unwrap_or(connection);
        self.current.insert(page, connection);
        Joined { page, connection }
    }

    fn is_current(&self, joined: Joined) -> bool {
        self.current.get(&joined.page) == Some(&joined.connection)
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
    let mut pages = shared.pages.lock().expect("the pages' lock");
    if pages.is_current(joined) {
        pages.current.remove(&joined.page);
    }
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
            why: "found no config folder (set HOME)".to_owned(),
        },
    };
    // A file that couldn't be read is never written over, as the desktop
    // app doesn't.
    let settings_path = shared
        .settings
        .as_ref()
        .filter(|_| !matches!(settings, SettingsFile::Unreadable { .. }));
    // A file that can't be read is left out: the page has no last version
    // of it to keep.
    let themes = themes::folder::path()
        .filter(|_| !joined.came_back())
        .map_or_default(|folder| themes::folder::read(&folder))
        .into_iter()
        .filter_map(|file| {
            Some(ThemeFile {
                name: file.name,
                text: file.text.ok()?,
            })
        })
        .collect();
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
        let image = store::image(&mut shared.db.lock().expect("the state's lock"));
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
    while let Some(Ok(message)) = socket.next().await {
        let Message::Text(text) = message else {
            continue;
        };
        match serde_json::from_str(&text) {
            Ok(write) => {
                // Held while it is applied, so the page's next connection
                // comes wholly before it or after.
                let pages = shared.pages.lock().expect("the pages' lock");
                if !pages.is_current(joined) {
                    return;
                }
                if let Err(why) = apply(shared, settings_path, write) {
                    eprintln!("rho-ui serve: {why}");
                }
            }
            Err(error) => eprintln!("rho-ui serve: the page sent a bad write: {error}"),
        }
        // Applied, or never will be: either way the page is done with it.
        if socket.send(Message::Text("".into())).await.is_err() {
            break;
        }
    }
    // Everything the page sent before it closed is applied.
    let _ = socket.close().await;
}

/// Applies `write`, the settings to the file at `settings`, if there is one
/// to write.
///
/// # Errors
///
/// Says why it couldn't be saved.
fn apply(shared: &Shared, settings: Option<&PathBuf>, write: StateWrite) -> Result<(), String> {
    match (write, settings) {
        (StateWrite::Sql { sql }, _) => shared
            .db
            .lock()
            .expect("the state's lock")
            .execute_batch(&sql)
            .map_err(|error| format!("couldn't save the page's state: {error}")),
        (StateWrite::Settings { text }, Some(path)) => store::write_atomic(path, &text)
            .map_err(|error| format!("couldn't save {}: {error}", path.display())),
        (StateWrite::Settings { .. }, None) => Ok(()),
    }
}
