//! The skills a machine's sessions would find, for Settings → Skills: reading
//! one, and one of its folder's other files, for their dialogs, writing a
//! `SKILL.md` whole, and deleting one of the user's own, kept as
//! [`super::changes`] keeps each kind's change.

use std::path::{Path, PathBuf};

use gpui_kit::{Context, Task};
use rho_ui_core::{
    agent_settings::ConfigRevision, Daemon, DaemonError, FsResolved, HostError, HostFile,
    SkillFolder, SkillInfo, SkillSource, SkillsFileGetResponse,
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
    pub(crate) fn source(&self) -> SkillSource {
        SkillSource::User {
            folder: self.folder,
        }
    }
}

/// What deleting a skill would delete, and the revision that says it is
/// still that.
pub(crate) struct Deletable {
    pub(crate) skill: SkillInfo,
    pub(crate) place: Place,
    pub(crate) revision: ConfigRevision,
}

/// What stands in the user's folder for one of their skills, which says what
/// a delete does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Place {
    /// A link to this folder: a delete removes only the link.
    Link(PathBuf),
    /// A folder of this many files, which all go.
    Folder(u64),
    /// A folder rho can't list whole, or with another file system mounted in
    /// it: rho refuses to delete it.
    Undeletable,
    /// A link or such a folder; which one, the machine didn't say.
    Unknown,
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
    /// `revision` or as a new one ([`Configured::save_file`]).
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
            let OwnSkill { folder, name } = skill;
            daemon.set_skill(folder, name, revision, text).await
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
    let Some(skill) = skill else {
        return Ok(None);
    };
    Ok(Some(Deletable {
        place: stands(daemon, &skill).await,
        skill,
        revision: read.revision,
    }))
}

/// What stands for the user's `skill`. Rho counts the files of every real
/// folder but one it wouldn't delete. The link it names may be the folder or
/// the `SKILL.md` in it, so then the folder is resolved to tell.
async fn stands(daemon: &Daemon, skill: &SkillInfo) -> Place {
    let link = match (skill.files, &skill.link) {
        (Some(files), _) => return Place::Folder(files),
        (None, None) => return Place::Undeletable,
        (None, Some(link)) => link,
    };
    match is_real(daemon, skill).await {
        Some(true) => Place::Undeletable,
        Some(false) => Place::Link(link.clone()),
        None => Place::Unknown,
    }
}

/// Whether the folder of the user's `skill` is one itself, rather than a link
/// to one: then it resolves to its name in the user's folder, wherever that
/// is. `None` when either can't be resolved, as a broken link can't.
async fn is_real(daemon: &Daemon, skill: &SkillInfo) -> Option<bool> {
    // The path is its machine's, whose separator may not be this one's.
    const SEPARATORS: [char; 2] = ['/', '\\'];
    let host = daemon.host()?;
    let path = skill.path.as_ref()?.to_str()?;
    let folder = path.strip_suffix("SKILL.md")?.trim_end_matches(SEPARATORS);
    let user = folder.strip_suffix(&*skill.name)?;
    let real = async |folder: &str| match host.look(Some(Path::new(folder)), None).await {
        Ok(looked) => match looked.resolved {
            Some(FsResolved::Folder { real, .. }) => Some(real),
            _ => None,
        },
        Err(_) => None,
    };
    let (folder, user) = futures::join!(real(folder), real(user));
    let (folder, user) = (folder?, user?);
    // Asked for with its separator, it may be answered with it.
    let user = user.as_str().trim_end_matches(SEPARATORS);
    let within = folder.as_str().strip_prefix(user);
    let name = within.and_then(|name| name.strip_prefix(SEPARATORS));
    Some(name.is_some_and(|name| name == skill.name))
}
