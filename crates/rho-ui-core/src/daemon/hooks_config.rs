//! Changes to one hook of a hooks file at a time, for Settings → MCP &
//! hooks: adding or editing it from a draft, turning it on or off and
//! removing it, through `rho/hooks/config/*`. Each change reads the file,
//! then writes against what it read, so a hand edit in between is refused
//! rather than lost; an edit also refuses to write over a hook that changed
//! since its draft was read. rho checks the whole file as a session would
//! load it before it writes any of it, then has the open sessions take the
//! change, each once its turn has ended ([`OpenSessions`]).

use rho_protocol::{
    methods, ErrorCode, HookConfigChange, HookConfigEntry, HooksConfigGetParams,
    HooksConfigGetResponse, HooksConfigScope, HooksConfigSetParams, SessionId,
};
use serde_json::Value;

use super::{Daemon, DaemonError, Enablement};
use crate::became::Became;
use crate::hook_draft::{HookDraft, HookProblem};

/// What the sessions open on a machine make of a change to its hooks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenSessions {
    /// Each takes it, once its turn has ended.
    Take,
    /// Some keep the hooks they run until rho restarts: those that started
    /// without this kind of hook, or all of them on a rho from before
    /// changes reached open sessions.
    Keep,
}

impl OpenSessions {
    /// As a daemon answered a change, with the sessions that keep their
    /// hooks. An older one doesn't say.
    pub(super) fn answered(needs_reopen: Option<&[SessionId]>) -> Self {
        match needs_reopen {
            Some([]) => Self::Take,
            Some(_) | None => Self::Keep,
        }
    }
}

/// Why a change to a hook didn't land.
#[derive(Clone, Debug, thiserror::Error)]
pub enum HookEditError {
    /// The daemon predates writing hooks (`rho/hooks/config/*`).
    #[error("Rho there is too old to change hooks")]
    TooOld,
    /// The hook isn't in its file any more, as a hand edit or another
    /// client left it.
    #[error("{0} isn't in its hooks file any more")]
    Missing(String),
    /// A hook added has the name of one its file has already.
    #[error("{0} is in the hooks file already")]
    Taken(String),
    /// The hook changed in its file since the draft was read from it.
    #[error("{0} changed in its hooks file since this opened")]
    Changed(String),
    /// The draft lacks something; the form says what first.
    #[error("the hook lacks something: {0:?}")]
    Draft(Vec<HookProblem>),
    /// The file couldn't be read first, so nothing was sent.
    #[error(transparent)]
    Unread(DaemonError),
    /// The daemon refused it, or the connection is gone.
    #[error(transparent)]
    Daemon(#[from] DaemonError),
}

impl HookDraft {
    /// Whether a save of it may write over `held`, the hooks of its file: a
    /// new one's name is free, and an edited one is as it was read.
    fn may_replace(&self, held: &[HookConfigEntry]) -> Result<(), HookEditError> {
        let id = self.id.trim();
        let before = held.iter().find(|hook| hook.id == id);
        match (self.origin(), before) {
            (None, Some(_)) => Err(HookEditError::Taken(id.to_owned())),
            (Some(_), None) => Err(HookEditError::Missing(id.to_owned())),
            (Some(origin), Some(before)) if origin != before => {
                Err(HookEditError::Changed(id.to_owned()))
            }
            _ => Ok(()),
        }
    }

    /// What became of its save to `file`, which holds `held` now.
    pub fn became(
        &self,
        file: &HooksConfigScope,
        held: &[HookConfigEntry],
    ) -> Became<Self, HookEditError> {
        let id = self.id.trim();
        let now = held.iter().find(|hook| hook.id == id).map(Self::from_entry);
        // Both read back and written by the form, as one hook has many
        // spellings: 60s is 1m.
        let sent = self.write(file).ok().and_then(|value| {
            let sent = HookConfigEntry::new(id.to_owned(), value);
            Self::from_entry(&sent).write(file).ok()
        });
        match now {
            Some(now) if sent.is_some() && now.write(file).ok() == sent => Became::Landed(now),
            _ => match self.may_replace(held) {
                Ok(()) => Became::Untouched,
                Err(why) => Became::Conflict(why),
            },
        }
    }
}

impl Daemon {
    /// The hooks of `file`, each with what it sets, and its revision;
    /// `None` from a daemon that predates `rho/hooks/config/get`.
    ///
    /// # Errors
    ///
    /// Fails if the file doesn't parse (`ConfigInvalid`: it must be fixed
    /// by hand), a project's file is the user's, or the connection is
    /// gone.
    pub async fn hooks_config(
        &self,
        file: &HooksConfigScope,
    ) -> Result<Option<HooksConfigGetResponse>, DaemonError> {
        let params = HooksConfigGetParams::new(file.clone());
        match self
            .client
            .request::<methods::HooksConfigGet>(&params)
            .await
        {
            Ok(read) => Ok(Some(read)),
            Err(error) if error.error_code() == Some(ErrorCode::MethodNotFound) => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    /// Writes `draft` to `file`: a new hook, whose name the file must not
    /// have, or over the hook it was read from ([`HookDraft::is_new`]).
    ///
    /// # Errors
    ///
    /// Fails if the daemon predates writing hooks, a hook added has a name
    /// the file has, the hook edited is gone or changed since its draft
    /// was read, the file changed meanwhile ([`DaemonError::Conflict`]),
    /// rho refuses the file the hook makes, with why, or the connection is
    /// gone.
    pub async fn save_hook(
        &self,
        file: &HooksConfigScope,
        draft: &HookDraft,
    ) -> Result<OpenSessions, HookEditError> {
        let id = draft.id.trim();
        let read = self.hooks_to_edit(file).await?;
        draft.may_replace(&read.hooks)?;
        let value = draft.write(file).map_err(HookEditError::Draft)?;
        let change = HookConfigChange::Put {
            id: id.to_owned(),
            value,
        };
        self.set_hooks_config(file, read.revision, change).await
    }

    /// Turns hook `id` of `file` on or off, keeping the rest of it.
    ///
    /// # Errors
    ///
    /// As [`Self::save_hook`], but for a taken name or a change since a
    /// draft.
    pub async fn set_hook_enabled(
        &self,
        file: &HooksConfigScope,
        id: &str,
        enablement: Enablement,
    ) -> Result<OpenSessions, HookEditError> {
        let (revision, hook) = self.hook(file, id).await?;
        let mut value = hook.value;
        if let Value::Object(fields) = &mut value {
            // A hook runs unless its table says otherwise, so on is the
            // table without the key.
            match enablement {
                Enablement::Enabled => {
                    fields.remove("enabled");
                }
                Enablement::Disabled => {
                    fields.insert("enabled".to_owned(), Value::Bool(false));
                }
            }
        }
        let change = HookConfigChange::Put {
            id: id.to_owned(),
            value,
        };
        self.set_hooks_config(file, revision, change).await
    }

    /// Removes hook `id` from `file`.
    ///
    /// # Errors
    ///
    /// As [`Self::set_hook_enabled`].
    pub async fn remove_hook(
        &self,
        file: &HooksConfigScope,
        id: &str,
    ) -> Result<OpenSessions, HookEditError> {
        let (revision, _) = self.hook(file, id).await?;
        let change = HookConfigChange::Remove { id: id.to_owned() };
        self.set_hooks_config(file, revision, change).await
    }

    /// The hooks of `file`, which a change then writes against.
    ///
    /// # Errors
    ///
    /// Fails if the daemon predates the method, or can't read the file.
    pub async fn hooks_to_edit(
        &self,
        file: &HooksConfigScope,
    ) -> Result<HooksConfigGetResponse, HookEditError> {
        let read = self.hooks_config(file).await;
        read.map_err(HookEditError::Unread)?
            .ok_or(HookEditError::TooOld)
    }

    /// `file`'s revision, and its hook `id`.
    async fn hook(
        &self,
        file: &HooksConfigScope,
        id: &str,
    ) -> Result<(rho_protocol::ConfigRevision, HookConfigEntry), HookEditError> {
        let read = self.hooks_to_edit(file).await?;
        let hook = read
            .hooks
            .into_iter()
            .find(|hook| hook.id == id)
            .ok_or_else(|| HookEditError::Missing(id.to_owned()))?;
        Ok((read.revision, hook))
    }

    async fn set_hooks_config(
        &self,
        file: &HooksConfigScope,
        revision: rho_protocol::ConfigRevision,
        change: HookConfigChange,
    ) -> Result<OpenSessions, HookEditError> {
        let params = HooksConfigSetParams::new(file.clone(), revision, vec![change]);
        let saved = self
            .client
            .request::<methods::HooksConfigSet>(&params)
            .await
            .map_err(DaemonError::from)?;
        Ok(OpenSessions::answered(saved.needs_reopen.as_deref()))
    }
}
