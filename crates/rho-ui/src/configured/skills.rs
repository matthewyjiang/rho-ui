//! The skills a machine's sessions would find, for Settings → Skills: reading
//! one, and one of its folder's other files, for their dialogs, writing a
//! `SKILL.md` whole, and deleting one of the user's own, kept as
//! [`super::changes`] keeps each kind's change.

use std::path::PathBuf;

use gpui_kit::{Context, Task};
use rho_ui_core::{
    agent_settings::ConfigRevision, Daemon, DaemonError, HostError, HostFile, SkillFolder,
    SkillInfo, SkillSource, SkillsFileGetResponse,
};

use super::{too_old, ChangeState, Changes, Configured, MachineConfig, Unsaved};
use crate::machines::MachineId;

/// A skill, as listed for a workspace, `None` for the daemon's home.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SkillKey {
    pub(crate) workspace: Option<PathBuf>,
    pub(crate) source: SkillSource,
    pub(crate) name: String,
}

/// One of the user's own skills, the same in every workspace.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct OwnSkill {
    pub(crate) folder: SkillFolder,
    pub(crate) name: String,
}

impl OwnSkill {
    fn source(&self) -> SkillSource {
        SkillSource::User {
            folder: self.folder,
        }
    }
}

/// What deleting a skill would delete, and the revision that says it is
/// still that.
pub(crate) struct Deletable {
    pub(crate) skill: SkillInfo,
    pub(crate) revision: ConfigRevision,
}

impl Configured {
    /// Reads skill `key` on `machine`, for its dialog; `None` when it isn't
    /// there any more, and then reads it all again, as the page still lists
    /// it.
    pub(crate) fn read_skill(
        &self,
        machine: &MachineId,
        key: SkillKey,
        cx: &mut Context<'_, Self>,
    ) -> Option<Task<Result<Option<SkillsFileGetResponse>, DaemonError>>> {
        let daemon = self.entry(machine)?.daemon.clone();
        let machine = machine.clone();
        Some(cx.spawn(async move |this, cx| {
            let place = key.workspace.as_deref();
            let found = daemon.skill_file(&key.source, &key.name, place).await?;
            if found.is_none() {
                let _ = this.update(cx, |this, cx| this.read_again(&machine, None, cx));
            }
            Ok(found)
        }))
    }

    /// Reads the file at `path` in the folder `folder` on `machine`, if it
    /// holds at most `limit` bytes.
    pub(crate) fn read_skill_folder_file(
        &self,
        machine: &MachineId,
        (folder, path): (PathBuf, String),
        limit: u64,
        cx: &mut Context<'_, Self>,
    ) -> Option<Task<Result<HostFile, HostError>>> {
        let daemon = self.entry(machine)?.daemon.clone();
        Some(cx.spawn(async move |_, _| match daemon.host() {
            Some(host) => host.read(&folder, &path, limit).await,
            None => Err(too_old().into()),
        }))
    }

    /// Writes `text` as the user's `skill` on `machine`, over the one read at
    /// `revision` or as a new one ([`Configured::save_file`]). One refused
    /// since an earlier write of it landed, whose answer was lost with its
    /// connection, is saved.
    pub(crate) fn save_skill(
        &mut self,
        machine: &MachineId,
        skill: OwnSkill,
        revision: Option<ConfigRevision>,
        text: String,
        cx: &mut Context<'_, Self>,
    ) -> Option<Task<Result<(), Unsaved>>> {
        let entry = self.entry_mut(machine)?;
        let daemon = entry.daemon.clone();
        let saved = async move {
            let adds = revision.is_none();
            let written =
                daemon.set_skill(skill.folder, skill.name.clone(), revision, text.clone());
            let Err(error) = written.await else {
                return Ok(());
            };
            // An edit that landed finds its own text as a change. One refused
            // for its text may find it too, and landed nothing.
            if !adds && !matches!(error, DaemonError::Conflict(_)) {
                return Err(error);
            }
            match daemon.skill_file(&skill.source(), &skill.name, None).await {
                Ok(Some(now)) if now.text.as_ref() == Some(&text) => Ok(()),
                _ => Err(error),
            }
        };
        Some(Self::save_file(machine, None, saved, cx))
    }

    /// Reads what deleting the user's `skill` on `machine` would delete now,
    /// to ask first; `None` when it isn't there any more, as
    /// [`Self::read_skill`].
    pub(crate) fn read_deletable(
        &self,
        machine: &MachineId,
        skill: OwnSkill,
        cx: &mut Context<'_, Self>,
    ) -> Option<Task<Result<Option<Deletable>, DaemonError>>> {
        let daemon = self.entry(machine)?.daemon.clone();
        let machine = machine.clone();
        Some(cx.spawn(async move |this, cx| {
            let source = skill.source();
            let found = deletable(&daemon, &source, &skill.name).await?;
            if found.is_none() {
                let _ = this.update(cx, |this, cx| this.read_again(&machine, None, cx));
            }
            Ok(found)
        }))
    }

    /// Whether the user's `skill` is being deleted.
    pub(crate) fn is_deleting_skill(&self, machine: &MachineId, skill: &OwnSkill) -> bool {
        self.entry(machine).is_some_and(|entry| {
            matches!(
                entry.skill_deletions.state(skill, entry.latest()),
                Some(ChangeState::Busy(()))
            )
        })
    }

    /// Deletes the user's `skill` on `machine`, still at `revision`; once
    /// the user confirmed. The task says why it failed: the page may have no
    /// row left to say it in.
    pub(crate) fn delete_skill(
        &mut self,
        machine: &MachineId,
        skill: OwnSkill,
        revision: ConfigRevision,
        cx: &mut Context<'_, Self>,
    ) -> Option<Task<Result<(), DaemonError>>> {
        fn deletions(entry: &mut MachineConfig) -> &mut Changes<OwnSkill, ()> {
            &mut entry.skill_deletions
        }
        let OwnSkill { folder, name } = skill.clone();
        let run = async move |daemon: Daemon| daemon.delete_skill(folder, name, revision).await;
        self.track(machine, deletions, (skill, (), None), cx, run)
    }
}

/// The user's skill `name` of `source`, to delete it as it is now. Its
/// revision is read before what is said of it: had it changed in between,
/// the daemon refuses that revision.
async fn deletable(
    daemon: &Daemon,
    source: &SkillSource,
    name: &str,
) -> Result<Option<Deletable>, DaemonError> {
    let Some(read) = daemon.skill_file(source, name, None).await? else {
        return Ok(None);
    };
    let listed = daemon.skills(None).await?.ok_or_else(too_old)?;
    let mut skills = listed.skills.into_iter();
    let skill = skills.find(|skill| skill.source == *source && skill.name == name);
    Ok(skill.map(|skill| Deletable {
        skill,
        revision: read.revision,
    }))
}
