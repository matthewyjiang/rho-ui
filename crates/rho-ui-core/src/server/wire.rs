//! What rho-ui and `rho-ui serve` say to each other. Each endpoint is a
//! WebSocket of its own, opened per use, as an ssh session channel is: one
//! per script or daemon connection.

use std::hash::{DefaultHasher, Hash as _, Hasher as _};

use serde::{Deserialize, Serialize};

#[cfg(doc)]
use crate::OfferState;
use crate::{AppOffer, DaemonError, Redial};

/// The port `rho-ui serve` listens on unless told: any free one would do,
/// but one that stays put keeps a bookmark or a tunnel working across
/// restarts, and a page's MCP sign-ins come back to it.
pub const DEFAULT_PORT: u16 = 8765;

/// The WebSocket subprotocol that carries the server's `token`: each
/// WebSocket offers it, and the server names it back when it accepts. A
/// browser's WebSocket takes no header of its own, but offers these.
#[must_use]
pub fn token_protocol(token: &str) -> String {
    format!("rho-ui-token.{token}")
}

/// The WebSocket subprotocol that names the page's rho-ui `version`, which
/// each WebSocket offers beside its token. The server answers only pages of
/// its own version, others with 409: the page and the server read each
/// other's messages, and write to one state database.
#[must_use]
pub fn version_protocol(version: &str) -> String {
    format!("rho-ui-version.{version}")
}

/// The header that names the page's version on a plain request to
/// [`PULSE`], as [`version_protocol`] does on a WebSocket.
pub const VERSION_HEADER: &str = "rho-ui-version";

/// The header on a 409 that names the state databases the server's version
/// reads, as [`UpdateStatus::schema`] does, for a page that slept through
/// the update: one that reads others would start its own over empty.
pub const SCHEMA_HEADER: &str = "rho-ui-schema";

/// The header that marks a 403 as the server's own, for a page whose
/// `Origin` isn't the `Host` asked: a proxy in front may refuse with one too.
pub const HOST_HEADER: &str = "rho-ui-host";

/// The query key that names a remote machine: on [`SCRIPT`] and
/// [`SOCKET`], `machine=HOST` does the work on ssh host `HOST` instead,
/// which the server reaches as the desktop app on its machine would.
pub const MACHINE: &str = "machine";

/// Without `machine`, lists literal SSH aliases. With it, signs in before
/// setup. The page sends an optional approved key as JSON; the server
/// answers with the aliases (empty on sign-in), or why it couldn't sign in.
pub const SSH: &str = "/ssh";

/// A new SSH key, bound to the name under which SSH would remember it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostKeyOffer {
    /// Resolved lookup name, including the port where applicable.
    pub name: String,
    /// The offered public key's SHA256 fingerprint in SSH notation.
    pub fingerprint: String,
}

/// What stopped the SSH login in Add machine.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SshProblem {
    /// First contact. No login or file change until this key is approved.
    Trust(HostKeyOffer),
    /// The key differs from the one recorded or explicitly approved.
    Changed,
    /// The host rejected the user's keys.
    Rejected,
    /// The Windows SSH server cannot run the Unix setup script.
    Windows,
    /// The machine didn't answer.
    Offline,
    /// A configuration or connection problem, in words for the user.
    Failed(String),
}

/// Runs a POSIX `sh` script, as `sh -s` in the server's home. The client
/// sends the script's input as one binary message; the server answers
/// with what it prints to stdout as binary messages, then one text
/// message, a [`ScriptEnd`] as JSON, and closes. Closing the WebSocket
/// first kills the script. The query may say [`OnRestart`].
pub const SCRIPT: &str = "/script";

/// What the server does about a [`SCRIPT`] under way when it restarts into
/// an update: `on_restart=ends` in the query for [`Self::Ends`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OnRestart {
    /// It waits for the script, unless a page says not to.
    #[default]
    Waits,
    /// It ends the script, which can as well run again.
    Ends,
}

/// Relays the Unix socket at the query's `path` (`/socket?path=...`):
/// binary messages each way carry its bytes, and either side closing
/// closes both. It is how the client reaches the daemon's socket, as ssh's
/// `direct-streamlocal` does.
pub const SOCKET: &str = "/socket";

/// Answers each text message with it, so a page knows its server still
/// listens. A browser lets a page send no ping of WebSocket's own, nor
/// says why a WebSocket failed: a POST here, with the token as its
/// `Authorization: Bearer`, is answered as a WebSocket is. 401 is for any
/// request without the token, and says nothing else. With it, 403, marked
/// with [`HOST_HEADER`], is for a page whose `Origin` isn't the `Host` asked,
/// as behind a proxy that changed that. 409, with [`SCHEMA_HEADER`], is for
/// one whose version, in [`VERSION_HEADER`], isn't the server's. 204 is for a
/// page it takes.
///
/// Pages of other versions ask it, and only they get the 409: change how it
/// is asked and what it answers only by adding to it.
pub const PULSE: &str = "/pulse";

/// How a [`SCRIPT`] ended, and what it wrote to stderr.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScriptEnd {
    /// The cause when SSH couldn't start the script, in addition to
    /// the words a page without this field reads from `ending`.
    #[cfg(feature = "ssh")]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ssh: Option<crate::SshFailure>,
    /// How it ended.
    pub ending: Ending,
    /// What it wrote to stderr.
    pub stderr: String,
    /// Whether the network kept the server from the machine, so trying
    /// again may get through. A page or a server from before this doesn't
    /// know it, and goes by `ending`.
    #[serde(default)]
    pub offline: bool,
}

impl From<&DaemonError> for ScriptEnd {
    /// How a script ended that `error` kept from running.
    fn from(error: &DaemonError) -> Self {
        Self {
            #[cfg(feature = "ssh")]
            ssh: match error {
                DaemonError::Ssh(failure) => Some(failure.clone()),
                _ => None,
            },
            ending: Ending::NotStarted(error.to_string()),
            stderr: String::new(),
            offline: error.redial() == Redial::Again,
        }
    }
}

/// How a script ended.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Ending {
    /// It exited with this status.
    Exited(i64),
    /// A signal killed it; which, in words for people.
    Killed(String),
    /// `sh` didn't start: why, in words for people.
    NotStarted(String),
}

/// The desktop app's own state on the server's machine, for the page to
/// share: its settings file, its custom themes and its state database. On
/// open the server sends a [`StateSnapshot`] as JSON text, then the
/// database's image, as SQLite serializes it, as one binary message. Text
/// messages from the client are [`StateWrite`]s, which the server applies
/// in order; it closes once the client has closed and it applied them all.
/// The server's later messages are [`StateNews`] as JSON text: an answer to
/// each write, the settings file and the custom themes when they change, and
/// which machines' projects' hooks it trusts.
///
/// A page whose connection went comes back with `?page=N`, the snapshot's
/// [`StateSnapshot::page`]. The server then applies nothing more from the
/// page's old connection, whose last writes may yet arrive, and sends the
/// settings alone. One that takes [`StateNews::Theme`] says which it has:
/// `themes=`, then each file's [`ThemeFile::digest`], with commas between.
pub const STATE: &str = "/state";

/// What `/state` sends first.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StateSnapshot {
    /// The settings file.
    pub settings: SettingsFile,
    /// The custom theme files, as read when the page opened.
    pub themes: Vec<ThemeFile>,
    /// The page's number, to come back with. A server from before that
    /// gives none, and answers no write.
    pub page: Option<u64>,
    /// As in [`StateNews::HookTrust`].
    #[serde(default)]
    pub trust_offs: u64,
    /// The folder the custom themes are in, to show a person. A server from
    /// before [`StateWrite::Theme`] gives none, and takes no theme.
    #[serde(default)]
    pub themes_folder: Option<String>,
}

/// The longest theme file a page may add, in bytes: over five times the
/// largest bundled one, `catppuccin.json`, which holds four themes in
/// 23,359.
pub const MAX_THEME_BYTES: usize = 128 * 1024;

/// A custom theme file: a `.json` file in the `themes` folder beside the
/// settings file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThemeFile {
    /// Its name in the folder.
    pub name: String,
    /// Its text; empty if it is `unreadable`.
    pub text: String,
    /// Why it couldn't be read, if it couldn't.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unreadable: Option<String>,
}

impl ThemeFile {
    /// A number that differs once the file does, for a page to say what it
    /// has. It is the same on every platform: no length goes in, as a `usize`
    /// is smaller in a browser.
    #[must_use]
    pub fn digest(&self) -> u64 {
        let mut hasher = DefaultHasher::new();
        self.name.hash(&mut hasher);
        self.text.hash(&mut hasher);
        self.unreadable.as_deref().unwrap_or("").hash(&mut hasher);
        hasher.finish()
    }
}

/// The settings file, as read.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SettingsFile {
    /// There is none yet.
    Missing,
    /// Its text.
    Text {
        /// The text.
        text: String,
    },
    /// It exists but couldn't be read, so nothing writes over it: why, in
    /// words for people.
    Unreadable {
        /// Why.
        why: String,
    },
}

/// A change the page made to the shared state.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum StateWrite {
    /// One write to the database, as SQL with its values in it.
    Sql {
        /// The statement.
        sql: String,
    },
    /// The settings changed in the page. The server writes only what did
    /// ([`super::settings::with_changes`]).
    Settings {
        /// The page's settings before. One from before 0.27 gives none, and
        /// its `text` is the whole file.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        was: Option<String>,
        /// The page's settings now.
        text: String,
        /// Its number among the page's changes, which count up. The server
        /// skips one it has saved, so a page that lost the answer and sends
        /// it again undoes nothing changed since.
        #[serde(default)]
        number: u64,
        /// The `trust_offs` the page last heard when it made the change. If
        /// the server's differs, it turns no trust on.
        #[serde(default)]
        trust_offs: u64,
    },
    /// Adds a custom theme file. The server checks it and names it; the
    /// answer says why it wasn't added.
    Theme {
        /// The file's text, [`MAX_THEME_BYTES`] at most.
        text: String,
    },
}

/// What the server says after the state.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum StateNews {
    /// It is done with the oldest write it hadn't answered.
    Answer {
        /// Why that isn't saved, in words for people, as "couldn't write …".
        unsaved: Option<String>,
    },
    /// The settings file changed, or may have with a write of the page's.
    Settings {
        /// Its text now.
        text: String,
    },
    /// Which machines' Rho trusts projects' hooks by the settings file, on
    /// each look at it while any does, once when some no longer does, and
    /// after each write of the settings. A page that hears nothing for a
    /// while trusts none, as someone may have turned it off.
    HookTrust {
        /// The file's lines that say so
        /// ([`super::settings::trust_lines`]).
        lines: String,
        /// How often anyone but the page turned some of it off, as far as
        /// the server saw.
        #[serde(default)]
        trust_offs: u64,
    },
    /// A custom theme file is new or changed. The next one follows once this
    /// one has arrived, so on a slow link other news waits for one at most.
    Theme {
        /// The file now.
        file: ThemeFile,
    },
    /// Some custom theme files are gone, said once the page has the rest.
    ThemesLeft {
        /// The names of those that aren't.
        names: Vec<String>,
    },
    /// Something a newer server says, which this version passes over.
    #[serde(other)]
    Unknown,
}

/// The server's own update. The server sends an [`UpdateStatus`] as JSON
/// text at once and whenever it changes; the client sends [`UpdateAsk`]s.
/// Every page is told the same, whichever asked, but for
/// [`UpdateStatus::others`].
pub const UPDATE: &str = "/update";

/// Whether a newer rho-ui is out for the server, and how updating it goes.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateStatus {
    /// The newer release, if one is out or installed. Never one for a
    /// server that doesn't update itself.
    pub offer: Option<AppOffer>,
    /// How the last check for a newer release went. No offer means that none
    /// is out only if this is [`Check::Done`].
    pub check: Check,
    /// How restarting into it goes.
    pub restart: RestartState,
    /// The `PRAGMA user_version` of the state databases that the version
    /// installed reads, once it is ([`OfferState::Installed`]). It starts one
    /// of another over empty, a page's own too. `None` then: it didn't say.
    pub schema: Option<i32>,
    /// What the pages other than the one told would lose in a restart.
    pub others: Holds,
}

/// How the server's last check for a newer release went.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Check {
    /// None ended yet.
    #[default]
    Pending,
    /// It found out whether one is out.
    Done,
    /// It didn't, as when GitHub is out of reach.
    Failed,
    /// This server never checks, as it doesn't update itself.
    Never,
}

/// What a page would lose if the server restarted now, as it says itself.
/// The server only passes it on: the page that restarts it asks first.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Holds {
    /// Work that it can't keep.
    pub unsaved: bool,
    /// An open terminal.
    pub terminal: bool,
}

/// How restarting the server into the program installed goes. If that can't
/// take over, the offer says so ([`OfferState::Failed`]) and the old server
/// goes on.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RestartState {
    /// Nobody asked for it.
    #[default]
    Idle,
    /// The server tries the new program beside itself.
    Trying,
    /// It waits for scripts to end, such as an install of Rho, but for
    /// those that say [`OnRestart::Ends`].
    Waiting {
        /// How many still run.
        scripts: usize,
    },
    /// The server restarts once each page has said [`UpdateAsk::Ready`], or
    /// took too long to.
    Restarting,
}

/// What a page asks of [`UPDATE`]. One that fits no more, as another page
/// asked first, does nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum UpdateAsk {
    /// Install the release on offer.
    Install,
    /// Restart into the program installed.
    Restart {
        /// Whether to stop the scripts that still run rather than wait.
        now: bool,
    },
    /// The page kept what it needs, and the server may go. Said anew each
    /// time the status comes to [`RestartState::Restarting`].
    Ready,
    /// The page now holds this, until it says otherwise or closes.
    Holds(Holds),
}
