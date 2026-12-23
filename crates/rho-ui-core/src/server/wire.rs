//! What rho-ui and `rho-ui serve` say to each other. Each endpoint is a
//! WebSocket of its own, opened per use, as an ssh session channel is: one
//! per script or daemon connection.

use std::hash::{DefaultHasher, Hash as _, Hasher as _};

use serde::{Deserialize, Serialize};

use crate::{DaemonError, Redial};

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

/// What starts the token in the URL `rho-ui serve` prints, `/#token=...`:
/// a fragment, which a browser sends nowhere.
pub const TOKEN_FRAGMENT: &str = "#token=";

/// The token in what a person pasted when the page asked for it: the URL
/// `rho-ui serve` printed, or the token alone. `None` if it holds neither.
#[must_use]
pub fn pasted_token(text: &str) -> Option<&str> {
    let text = text.trim();
    let token = text
        .rsplit_once(TOKEN_FRAGMENT)
        .map_or(text, |(_, token)| token);
    (!token.is_empty() && token.bytes().all(|byte| byte.is_ascii_alphanumeric())).then_some(token)
}

/// The query key that names a remote machine: on [`SCRIPT`] and
/// [`SOCKET`], `machine=HOST` does the work on ssh host `HOST` instead,
/// which the server reaches as the desktop app on its machine would.
pub const MACHINE: &str = "machine";

/// Runs a POSIX `sh` script, as `sh -s` in the server's home. The client
/// sends the script's input as one binary message; the server answers
/// with what it prints to stdout as binary messages, then one text
/// message, a [`ScriptEnd`] as JSON, and closes. Closing the WebSocket
/// first kills the script.
pub const SCRIPT: &str = "/script";

/// Relays the Unix socket at the query's `path` (`/socket?path=...`):
/// binary messages each way carry its bytes, and either side closing
/// closes both. It is how the client reaches the daemon's socket, as ssh's
/// `direct-streamlocal` does.
pub const SOCKET: &str = "/socket";

/// Answers each text message with it, so a page knows its server still
/// listens. A browser lets a page send no ping of WebSocket's own, nor
/// says why a WebSocket failed: a plain request here, with the token as its
/// `Authorization: Bearer`, is answered 401 if the server refuses it.
pub const PULSE: &str = "/pulse";

/// What a page asks on [`PULSE`]. Some WebSocket relays close a WebSocket
/// once they carry an empty message, so the ask has a byte, and the server
/// answers an empty one, a page's from before this, with this.
pub const PULSE_ASK: &str = "?";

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

#[cfg(test)]
mod tests {
    use super::pasted_token;

    /// A person pastes the printed URL, its token alone, or something else,
    /// with the spaces a copy picks up.
    #[test]
    fn a_pasted_url_or_token_gives_the_token() {
        let cases = [
            ("http://127.0.0.1:8765/#token=ab12", Some("ab12")),
            ("  https://box.example/#token=ab12\n", Some("ab12")),
            ("#token=ab12", Some("ab12")),
            ("ab12", Some("ab12")),
            ("http://127.0.0.1:8765/", None),
            ("http://127.0.0.1:8765/#token=", None),
            ("ab 12", None),
            ("", None),
            ("   ", None),
        ];
        for (pasted, token) in cases {
            assert_eq!(pasted_token(pasted), token, "{pasted:?}");
        }
    }
}
