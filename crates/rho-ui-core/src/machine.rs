//! What names a machine, a session on it and a folder on it, the keys the
//! session list ([`crate::session_list`]) and every client's state share.

use std::{fmt, path::PathBuf, sync::Arc};

use serde::{Deserialize, Serialize};

use crate::{DaemonId, SessionId};

/// Names a machine in the settings and the state database: [`LOCAL`] for
/// this one, else the ID the settings give a remote machine, which stays
/// as its address changes. An ssh machine's is its host when added.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(from = "String", into = "String")]
pub struct MachineId(Arc<str>);

/// The ID of this machine. No remote machine may use it.
pub const LOCAL: &str = "local";

/// What a [`MachineId::linked`] begins with.
const LINKED: &str = "daemon=";

impl MachineId {
    /// This machine.
    pub fn local() -> Self {
        Self(LOCAL.into())
    }

    /// The remote machine of ID `id`.
    pub fn remote(id: &str) -> Self {
        Self(id.into())
    }

    /// A new remote machine's ID: `base` with what the settings file can't
    /// keep in an ID made a `-`, and a number after it when another
    /// machine, for which `taken` says so, has it.
    ///
    /// # Panics
    ///
    /// Never in practice: it panics only if every numbered ID up to
    /// `u32::MAX` is taken.
    pub fn new_remote(base: &str, taken: impl Fn(&str) -> bool) -> Self {
        let clean: String = base
            .chars()
            .map(|c| {
                if c.is_whitespace() || c == '=' {
                    '-'
                } else {
                    c
                }
            })
            .collect();
        let clean = clean.trim_start_matches('-');
        let clean = if clean.is_empty() { "machine" } else { clean };
        let free = |id: &str| id != LOCAL && !taken(id);
        let id = std::iter::once(clean.to_owned())
            .chain((2..=u32::MAX).map(|n| format!("{clean}-{n}")))
            .find(|id| free(id))
            .expect("some number is free");
        Self(id.into())
    }

    /// The ID as the settings write it.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// A machine rho-ui doesn't reach, seen through a link from one it
    /// does: its daemon `daemon`'s. `=` keeps it apart from every machine
    /// of the settings, whose IDs can't hold one.
    pub fn linked(daemon: &DaemonId) -> Self {
        Self(format!("{LINKED}{daemon}").into())
    }

    /// The daemon of a machine rho-ui sees through a link
    /// ([`Self::linked`]); `None` for one it reaches.
    pub fn linked_daemon(&self) -> Option<DaemonId> {
        DaemonId::new(self.0.strip_prefix(LINKED)?).ok()
    }

    /// Whether this is the machine rho-ui runs on, whose files it can read
    /// itself: to find a folder's git repository, or to offer the desktop's
    /// folder chooser.
    pub fn is_local(&self) -> bool {
        &*self.0 == LOCAL
    }

    /// What the keychain keeps the token as that the bridge at `address`,
    /// the machine's, takes.
    #[cfg(keychain)]
    pub fn token_account(&self, address: &crate::BridgeAddress) -> crate::TokenAccount {
        crate::TokenAccount::new(self, address)
    }
}

impl From<String> for MachineId {
    fn from(id: String) -> Self {
        Self(id.into())
    }
}

impl From<MachineId> for String {
    fn from(id: MachineId) -> Self {
        id.0.as_ref().to_owned()
    }
}

/// For IDs read back from the state database.
impl From<&str> for MachineId {
    fn from(id: &str) -> Self {
        Self(id.into())
    }
}

impl fmt::Display for MachineId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// A session on a machine. Session IDs are only unique within one daemon,
/// and one daemon can be reached as two machines (`local` and `ssh
/// localhost`), so the machine is part of every session's key.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SessionKey {
    /// The machine whose daemon holds it.
    pub machine: MachineId,
    /// Its ID, as that daemon issued it.
    pub id: SessionId,
}

impl SessionKey {
    /// Session `id` on `machine`.
    pub fn new(machine: MachineId, id: SessionId) -> Self {
        Self { machine, id }
    }

    /// For tests: session `id` on this machine.
    #[cfg(any(test, feature = "test-support"))]
    pub fn local(id: &str) -> Self {
        Self::new(MachineId::local(), SessionId::from(id))
    }
}

/// `machine-id`, as element IDs use it.
impl fmt::Display for SessionKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}-{}", self.machine, self.id)
    }
}

/// A folder on a machine.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Place {
    /// The machine it is on.
    pub machine: MachineId,
    /// Its path, as that machine reads it.
    pub path: PathBuf,
}

impl Place {
    /// `path` on `machine`.
    pub fn new(machine: MachineId, path: impl Into<PathBuf>) -> Self {
        Self {
            machine,
            path: path.into(),
        }
    }

    /// For tests: `path` on this machine.
    #[cfg(any(test, feature = "test-support"))]
    pub fn local(path: impl Into<PathBuf>) -> Self {
        Self::new(MachineId::local(), path)
    }
}
