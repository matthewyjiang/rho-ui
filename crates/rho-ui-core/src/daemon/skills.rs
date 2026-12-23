//! The skills a machine's sessions would find, used or not, and the daemon
//! user's own, the folders of `~/.rho/skills/` and `~/.agents/skills/`, added,
//! edited and deleted through the daemon (`rho/skills/*`). Only a skill's
//! `SKILL.md` can be written; [`crate::Host::read`] reads its other files. A
//! write sends back the revision it read, and a stale one is refused as
//! [`DaemonError::Conflict`].

use std::path::Path;

use rho_protocol::{
    methods, ClientEnvironment, ConfigRevision, ErrorCode, SkillFolder, SkillSource,
    SkillsDeleteParams, SkillsFileGetParams, SkillsFileGetResponse, SkillsFileSetParams,
    SkillsListParams, SkillsListResponse,
};

use super::{Daemon, DaemonError};

impl Daemon {
    /// Every skill a session in `workspace`, or in no project, would find,
    /// those it doesn't use included, each with why. `None` from a daemon
    /// that predates the listing.
    ///
    /// # Errors
    ///
    /// Fails if the daemon refuses `workspace` or can't read one of the
    /// user's folders, or the connection is gone.
    pub async fn skills(
        &self,
        workspace: Option<&Path>,
    ) -> Result<Option<SkillsListResponse>, DaemonError> {
        let params = SkillsListParams::new(
            workspace.map(Path::to_path_buf),
            ClientEnvironment::clone(&self.environment),
        );
        match self.client.request::<methods::SkillsList>(&params).await {
            Ok(listed) => Ok(Some(listed)),
            Err(error) if error.error_code() == Some(ErrorCode::MethodNotFound) => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    /// The `SKILL.md` of the skill [`Self::skills`] lists for `workspace` as
    /// `name` of `source`, and the names of its folder's other files; `None`
    /// when the user has no such skill any more.
    ///
    /// # Errors
    ///
    /// Fails if the daemon can't read it, or lists no such skill of another
    /// source than the user's, or the connection is gone.
    pub async fn skill_file(
        &self,
        source: &SkillSource,
        name: &str,
        workspace: Option<&Path>,
    ) -> Result<Option<SkillsFileGetResponse>, DaemonError> {
        // The user's own are the same in every workspace, so one refused
        // isn't there. Any other may be refused for a reason worth showing.
        let own = matches!(source, SkillSource::User { .. });
        let params = SkillsFileGetParams::new(
            source.clone(),
            name.to_owned(),
            workspace.filter(|_| !own).map(Path::to_path_buf),
            ClientEnvironment::clone(&self.environment),
        );
        match self.client.request::<methods::SkillsFileGet>(&params).await {
            Ok(read) => Ok(Some(read)),
            Err(error) if own && error.error_code() == Some(ErrorCode::InvalidParams) => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    /// Writes `text` as the `SKILL.md` of the user's skill `name` in
    /// `folder`: over the one read at `revision`, or as a new skill when
    /// `None`.
    ///
    /// # Errors
    ///
    /// [`DaemonError::Conflict`] if its `SKILL.md` changed since `revision`,
    /// or another rho is changing the user's skills. Also fails if a session
    /// would skip `text`, a new skill's name is taken, the skill is a link,
    /// or the connection is gone, which leaves unknown whether it was
    /// written.
    pub async fn set_skill(
        &self,
        folder: SkillFolder,
        name: String,
        revision: Option<ConfigRevision>,
        text: String,
    ) -> Result<(), DaemonError> {
        let params = SkillsFileSetParams::new(folder, name, revision, text);
        self.client
            .request::<methods::SkillsFileSet>(&params)
            .await?;
        Ok(())
    }

    /// Deletes the user's skill `name` in `folder` for good: its folder with
    /// every file in it, or only the link when it is one. The request is
    /// the confirmation: ask the user first.
    ///
    /// # Errors
    ///
    /// [`DaemonError::Conflict`] if any of its files changed since
    /// `revision`, or where its link leads, or another rho is changing the
    /// user's skills: nothing was deleted. Also fails if it can't be
    /// deleted, or only in part, or the connection is gone.
    pub async fn delete_skill(
        &self,
        folder: SkillFolder,
        name: String,
        revision: ConfigRevision,
    ) -> Result<(), DaemonError> {
        let params = SkillsDeleteParams::new(folder, name, revision);
        self.client
            .request::<methods::SkillsDelete>(&params)
            .await?;
        Ok(())
    }
}
