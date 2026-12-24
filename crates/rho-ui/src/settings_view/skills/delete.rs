//! Deleting one of the user's skills. Its folder goes with every file in it
//! and can't be brought back, so the question says what is there now, read
//! again as it is asked, and rho deletes only what still is just that. One
//! that is only a link loses the link, and the question says what stays. One
//! that rho wouldn't delete isn't asked about: the page says why.

use std::rc::Rc;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::{App, Context, SharedString, WeakEntity, Window};
use rho_ui_core::{DaemonError, SkillFolder};

use super::{super::configured::Shown, place};
use crate::{
    configured::{Deletable, OwnSkill, Place},
    confirm::{Confirmation, Stakes},
    failure,
    machines::MachineId,
    settings_view::{controls::Open, SettingsView},
    words::counted,
    workspaces::tilde,
};

/// A row's Delete… for the user's `skill`.
pub(super) fn asks(view: WeakEntity<SettingsView>, skill: OwnSkill) -> Open {
    Rc::new(move |window, cx| {
        let _ = view.update(cx, |view, cx| {
            view.ask_to_delete_skill(skill.clone(), window, cx);
        });
    })
}

/// Says why `skill` wasn't deleted, or not all of it, in a notice, which
/// stays until it is dismissed: the skill may have no row any more.
fn tell(skill: &OwnSkill, why: SharedString, window: &mut Window, cx: &mut App) {
    failure::tell(format!("Couldn't delete {}", skill.name), why, window, cx);
}

/// Why nothing was asked of the machine labelled `label`.
fn disconnected(label: &str) -> SharedString {
    format!("{label} isn't connected.").into()
}

/// The title and text that say why the delete of `skill`, on the machine
/// labelled `label`, failed with `error`. Without an answer from rho it may be
/// gone or not, so they claim neither.
fn undeleted(skill: &OwnSkill, label: &str, error: DaemonError) -> (String, SharedString) {
    let unanswered = format!("Rho didn't say whether it deleted {}", skill.name);
    let failed = format!("Couldn't delete {}", skill.name);
    match error {
        DaemonError::Closed | DaemonError::Stopping(_) => {
            let why = format!(
                "The connection to {label} dropped first. Once it's back, the list shows whether \
                 the skill is still there."
            );
            (unanswered, why.into())
        }
        // Rho UI hung up on something it couldn't read, and says to update.
        DaemonError::Unreachable(why) => (unanswered, why.into()),
        DaemonError::Conflict(_) => {
            let why = "It changed after you were asked, or another Rho is changing your skills.";
            (failed, why.into())
        }
        // It may have been deleted in part, which the reason says.
        error => (failed, error.to_string().into()),
    }
}

impl SettingsView {
    /// Reads what deleting `skill` would delete, then asks. Asking for
    /// another meanwhile drops this one.
    fn ask_to_delete_skill(
        &mut self,
        skill: OwnSkill,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let machine = self.machine(cx);
        let read = self.configured.configured.update(cx, |configured, cx| {
            configured.read_deletable(&machine, skill.clone(), cx)
        });
        let Some(read) = read else {
            let label = self.machine_list.read(cx).label(&machine);
            tell(&skill, disconnected(&label), window, cx);
            return;
        };
        self.skills.asking = Some(cx.spawn_in(window, async move |this, cx| {
            let read = read.await;
            let _ = this.update_in(cx, |this, window, cx| match read {
                Ok(Some(found)) => this.confirm_deletion(&machine, skill, found, window, cx),
                Ok(None) => {}
                Err(error) => tell(&skill, error.to_string().into(), window, cx),
            });
        }));
    }

    /// Asks before deleting `skill`, which is as `found`.
    fn confirm_deletion(
        &self,
        machine: &MachineId,
        skill: OwnSkill,
        found: Deletable,
        window: &mut Window,
        cx: &mut App,
    ) {
        let home = self.configured.workspaces.read(cx).home(machine);
        let shown = Shown {
            machine,
            label: &self.machine_list.read(cx).label(machine),
            home: home.as_deref(),
        };
        let label = shown.label.to_owned();
        let Some(consequence) = consequence(&found, skill.folder, &shown) else {
            let path = place(&found.skill, shown.home);
            let why = format!(
                "Rho can't read everything in {path}, or another file system is mounted in it, \
                 so it doesn't delete it."
            );
            tell(&skill, why.into(), window, cx);
            return;
        };
        let configured = self.configured.configured.clone();
        let (title, machine) = (format!("Delete {}?", skill.name), machine.clone());
        Confirmation {
            icon: Lucide::Trash,
            stakes: Stakes::Loss,
            title: title.into(),
            consequence: consequence.into(),
            confirm: "Delete".into(),
        }
        .ask(window, cx, move |window, cx| {
            let deleted = configured.update(cx, |configured, cx| {
                configured.delete_skill(&machine, skill.clone(), found.revision, cx)
            });
            let Some(deleted) = deleted else {
                tell(&skill, disconnected(&label), window, cx);
                return;
            };
            window
                .spawn(cx, async move |cx| {
                    let Err(error) = deleted.await else {
                        return;
                    };
                    let (title, why) = undeleted(&skill, &label, error);
                    let _ = cx.update(|window, cx| failure::tell(title, why, window, cx));
                })
                .detach();
        });
    }
}

/// What deleting `found` of the user's `folder` loses; `None` when rho
/// refuses to.
fn consequence(found: &Deletable, folder: SkillFolder, shown: &Shown<'_>) -> Option<String> {
    let (path, machine) = (place(&found.skill, shown.home), shown.place());
    let what = match &found.place {
        Place::Link(target) => format!(
            "This deletes only the link {path} on {machine}. The folder it links to, {}, stays.",
            tilde(target, shown.home)
        ),
        Place::Folder(files) => {
            let files = match files {
                0 => "which holds no files".to_owned(),
                files => format!("with the {} in it", counted(*files, "file")),
            };
            // Not that the target of its `SKILL.md` stays: it may be in this
            // folder.
            let stays = match found.skill.link {
                Some(_) => " Files outside it that it links to stay.",
                None => "",
            };
            format!(
                "This deletes the folder {path} on {machine}, {files}. This can't be undone.{stays}"
            )
        }
        Place::Unknown => format!(
            "Rho UI can't tell whether {path} on {machine} is a link or a folder. If it's a link, \
             only the link goes. If it's a folder, Rho won't delete it."
        ),
        Place::Undeletable => return None,
    };
    Some(match folder {
        SkillFolder::Agents => {
            format!("{what} Other agents that use ~/.agents/skills lose it too.")
        }
        _ => what,
    })
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use rho_ui_core::{
        agent_settings::ConfigRevision, DaemonError, SkillAccess, SkillFolder, SkillInfo,
        SkillSource, SkillStatus,
    };

    use super::{super::super::configured::Shown, consequence, undeleted};
    use crate::{
        configured::{Deletable, OwnSkill, Place},
        machines::MachineId,
    };

    /// The question is the last word before files go for good: it tells a
    /// folder, whose files are lost, from a link, whose target stays.
    #[test]
    fn a_question_says_what_a_delete_loses() {
        let machine = MachineId::local();
        let shown = Shown {
            machine: &machine,
            label: "local",
            home: Some(Path::new("/home/me")),
        };
        let asked = |link: Option<&str>, place| {
            let source = SkillSource::User {
                folder: SkillFolder::Rho,
            };
            let skill = SkillInfo::new(
                "a".to_owned(),
                None,
                source,
                Some("/home/me/.rho/skills/a/SKILL.md".into()),
                link.map(Into::into),
                None,
                SkillAccess::ReadOnly,
                None,
                SkillStatus::Used,
            );
            let found = Deletable {
                skill,
                place,
                revision: ConfigRevision::new("1"),
            };
            consequence(&found, SkillFolder::Rho, &shown)
        };
        let lost = "can't be undone";
        for (link, place, says, never) in [
            (
                None,
                Place::Folder(4),
                vec!["~/.rho/skills/a", "4 files", lost],
                "links to",
            ),
            (
                Some("/home/me/b"),
                Place::Link("/home/me/b".into()),
                vec!["only the link", "~/b"],
                lost,
            ),
            (
                Some("/home/me/b.md"),
                Place::Folder(2),
                vec!["2 files", lost, "outside it"],
                "b.md",
            ),
        ] {
            let asked = asked(link, place).expect("asked");
            for part in says {
                assert!(asked.contains(part), "{part:?} in {asked:?}");
            }
            assert!(!asked.contains(never), "{asked:?}");
        }
    }

    /// Rho may have deleted it before Rho UI hung up on what it couldn't read.
    #[test]
    fn an_answer_it_cant_read_claims_nothing() {
        let skill = OwnSkill {
            folder: SkillFolder::Rho,
            name: "a".to_owned(),
        };
        let error = DaemonError::Unreachable("Update Rho UI.".to_owned());
        let (title, why) = undeleted(&skill, "local", error);
        assert_eq!(title, "Rho didn't say whether it deleted a");
        assert_eq!(why, "Update Rho UI.", "it says what to do");
    }
}
