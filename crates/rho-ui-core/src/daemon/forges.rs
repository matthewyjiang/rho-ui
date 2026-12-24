//! Changes to one forge of the daemon's `config.toml` at a time, for
//! Settings → Source control: adding or editing one from a draft, and
//! removing one, through `rho/config/table/*`. An entry names a program
//! the daemon runs as the user, so only a person's own save calls these.
//!
//! Each change reads the table, checks the entry is still as the draft or
//! the page read it, then writes against that revision: a hand edit is
//! refused rather than lost, and one of another entry is no matter.

use rho_protocol::{ConfigTable, TableChange, TableEntry};

use super::{Daemon, DaemonError, TableRead};
use crate::became::Became;
use crate::forge_draft::{ForgeDraft, ForgeProblem};

/// Why a change to a forge didn't land.
#[derive(Clone, Debug, thiserror::Error)]
pub enum ForgeEditError {
    /// The daemon predates `rho/config/table/*`.
    #[error("Rho there is too old to change its forges.")]
    TooOld,
    /// The entry edited isn't in `config.toml` any more, as a hand edit or
    /// another client left it.
    #[error("{0} isn't in config.toml any more. Close this and add it again.")]
    Missing(String),
    /// `config.toml` has an entry for the host already.
    #[error("{0} has a forge in config.toml already. Edit that one.")]
    Taken(String),
    /// The entry changed in `config.toml` since it was read.
    #[error("{0} changed in config.toml meanwhile. Start again from its row.")]
    Changed(String),
    /// The table changed between the change's read and its write
    /// (`ConfigConflict`).
    #[error("config.toml changed meanwhile. Try again.")]
    Raced,
    /// The draft lacks something; the form says what first.
    #[error("the forge lacks something: {0:?}")]
    Draft(Vec<ForgeProblem>),
    /// The table couldn't be read first, so nothing was sent.
    #[error(transparent)]
    Unread(DaemonError),
    /// The daemon refused it, or the connection is gone.
    #[error(transparent)]
    Daemon(DaemonError),
}

impl From<DaemonError> for ForgeEditError {
    fn from(error: DaemonError) -> Self {
        match error {
            DaemonError::Conflict(_) => Self::Raced,
            error => Self::Daemon(error),
        }
    }
}

impl ForgeDraft {
    /// Whether a save of it as `put` may write over `held`, the entries of
    /// `config.toml`: the one it edits is as it was read, and another host
    /// is free.
    fn may_replace(&self, put: &TableEntry, held: &[TableEntry]) -> Result<(), ForgeEditError> {
        let at = |host: &str| held.iter().find(|entry| entry.key == host);
        if let Some(origin) = self.origin() {
            match at(&origin.key) {
                None => return Err(ForgeEditError::Missing(origin.key.clone())),
                Some(now) if now != origin => {
                    return Err(ForgeEditError::Changed(origin.key.clone()));
                }
                Some(_) => {}
            }
        }
        let own = self.origin().is_some_and(|origin| origin.key == put.key);
        if !own && at(&put.key).is_some() {
            return Err(ForgeEditError::Taken(put.key.clone()));
        }
        Ok(())
    }

    /// The host its entry had, if `put` moves it to another.
    fn renamed_from(&self, put: &TableEntry) -> Option<&String> {
        let own = self.origin().map(|origin| &origin.key);
        own.filter(|own| **own != put.key)
    }

    /// What became of its save to `config.toml`, which holds `held` now. A
    /// renamed one landed only if its old host is gone.
    pub fn became(&self, held: &[TableEntry]) -> Became<Self, ForgeEditError> {
        let put = match self.write() {
            Ok(put) => put,
            Err(problems) => return Became::Conflict(ForgeEditError::Draft(problems)),
        };
        let at = |host: &str| held.iter().find(|entry| entry.key == host);
        // Compared as the form writes it.
        let now = at(&put.key)
            .and_then(Self::from_entry)
            .filter(|now| now.write().is_ok_and(|now| now == put));
        let moved = self.renamed_from(&put).is_none_or(|own| at(own).is_none());
        match now {
            Some(now) if moved => Became::Landed(now),
            _ => match self.may_replace(&put, held) {
                Ok(()) => Became::Untouched,
                Err(why) => Became::Conflict(why),
            },
        }
    }
}

impl Daemon {
    /// The entries of `config.toml`'s forges, as they are now.
    ///
    /// # Errors
    ///
    /// Fails if the daemon can't read `config.toml`, is too old or can't be
    /// asked.
    pub async fn forge_entries(&self) -> Result<Vec<TableEntry>, ForgeEditError> {
        Ok(self.forges_table().await?.entries)
    }

    /// Writes `draft` to `config.toml`: as a new forge, or over the entry
    /// it was read from, which goes in the same write if the host changed.
    ///
    /// # Errors
    ///
    /// Fails if the host has another entry, the entry edited is gone or
    /// changed, the draft lacks something, or the daemon refuses the entry
    /// or can't be asked.
    pub async fn save_forge(&self, draft: &ForgeDraft) -> Result<(), ForgeEditError> {
        let put = draft.write().map_err(ForgeEditError::Draft)?;
        let read = self.forges_table().await?;
        draft.may_replace(&put, &read.entries)?;
        let old = draft.renamed_from(&put).cloned();
        let mut changes: Vec<TableChange> = old
            .map(|key| TableChange::Remove { key })
            .into_iter()
            .collect();
        changes.push(TableChange::Put {
            key: put.key,
            value: put.value,
        });
        self.set_config_table(ConfigTable::Forges, read.revision, changes)
            .await?;
        Ok(())
    }

    /// Removes `entry` from `config.toml`; one already gone is no error.
    ///
    /// # Errors
    ///
    /// Fails if the entry changed since it was read, or the daemon refuses
    /// or can't be asked.
    pub async fn remove_forge(&self, entry: &TableEntry) -> Result<(), ForgeEditError> {
        let read = self.forges_table().await?;
        match read.entries.iter().find(|now| now.key == entry.key) {
            None => return Ok(()),
            Some(now) if now != entry => {
                return Err(ForgeEditError::Changed(entry.key.clone()));
            }
            Some(_) => {}
        }
        let change = TableChange::Remove {
            key: entry.key.clone(),
        };
        self.set_config_table(ConfigTable::Forges, read.revision, vec![change])
            .await?;
        Ok(())
    }

    async fn forges_table(&self) -> Result<TableRead, ForgeEditError> {
        let read = self.config_table(ConfigTable::Forges).await;
        read.map_err(ForgeEditError::Unread)?
            .ok_or(ForgeEditError::TooOld)
    }
}
