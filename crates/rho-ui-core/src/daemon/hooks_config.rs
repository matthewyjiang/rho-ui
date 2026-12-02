//! Changes to one hook of a hooks file at a time, for Settings → MCP &
//! hooks: adding or editing it from a draft, turning it on or off and
//! removing it, through `rho/hooks/config/*`. Each change reads the file,
//! then writes against what it read, so a hand edit in between is refused
//! rather than lost; an edit also refuses to write over a hook that changed
//! since its draft was read. rho checks the whole file as a session would
//! load it before it writes any of it.

use rho_protocol::{
    methods, ErrorCode, HookConfigChange, HookConfigEntry, HooksConfigGetParams,
    HooksConfigGetResponse, HooksConfigScope, HooksConfigSetParams,
};
use serde_json::Value;

use super::{Daemon, DaemonError, Enablement};
use crate::hook_draft::{HookDraft, HookProblem};

/// Why a change to a hook didn't land.
#[derive(Debug, thiserror::Error)]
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
    #[error(
        "{0} changed in its hooks file since this was opened. Cancel, then edit it again to \
         start from what it holds now."
    )]
    Changed(String),
    /// The draft lacks something; the form says what first.
    #[error("the hook lacks something: {0:?}")]
    Draft(Vec<HookProblem>),
    /// The daemon refused it, or the connection is gone.
    #[error(transparent)]
    Daemon(#[from] DaemonError),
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
    ) -> Result<(), HookEditError> {
        let id = draft.id.trim();
        let read = self
            .hooks_config(file)
            .await?
            .ok_or(HookEditError::TooOld)?;
        let before = read.hooks.iter().find(|hook| hook.id == id);
        match (draft.origin(), before) {
            (None, Some(_)) => return Err(HookEditError::Taken(id.to_owned())),
            (Some(_), None) => return Err(HookEditError::Missing(id.to_owned())),
            (Some(origin), Some(before)) if origin != before => {
                return Err(HookEditError::Changed(id.to_owned()));
            }
            _ => {}
        }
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
    ) -> Result<(), HookEditError> {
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
    ) -> Result<(), HookEditError> {
        let (revision, _) = self.hook(file, id).await?;
        let change = HookConfigChange::Remove { id: id.to_owned() };
        self.set_hooks_config(file, revision, change).await
    }

    /// `file`'s revision, and its hook `id`.
    async fn hook(
        &self,
        file: &HooksConfigScope,
        id: &str,
    ) -> Result<(rho_protocol::ConfigRevision, HookConfigEntry), HookEditError> {
        let read = self
            .hooks_config(file)
            .await?
            .ok_or(HookEditError::TooOld)?;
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
    ) -> Result<(), HookEditError> {
        let params = HooksConfigSetParams::new(file.clone(), revision, vec![change]);
        self.client
            .request::<methods::HooksConfigSet>(&params)
            .await
            .map_err(DaemonError::from)?;
        Ok(())
    }
}
