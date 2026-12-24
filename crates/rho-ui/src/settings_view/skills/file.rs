//! A skill's `SKILL.md` as text, in a [`FileDialog`], over the names of its
//! folder's other files, each of which opens in one of its own, read-only.
//! One of the user's own is written whole through its machine's rho, which
//! checks that a session would load it; any other is only shown.

use std::{cell::RefCell, path::PathBuf, rc::Rc};

use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex, v_flex, ActiveTheme as _, Sizable as _,
};
use gpui_kit::{
    div, uniform_list, AnyElement, App, Entity, FocusHandle, FontWeight, IntoElement as _,
    ParentElement as _, SharedString, Styled as _, Task, Window,
};
use rho_ui_core::{
    agent_settings::ConfigRevision, HostFile, SkillAccess, SkillFile, SkillFolder, SkillInfo,
    SkillSource, SkillStatus,
};

use super::{folder, key, own};
use crate::{
    configured::{Answer, Configured, OwnSkill, SkillKey, Unsaved},
    design::space,
    machines::MachineId,
    settings_view::{
        configured::Spot,
        controls::Open,
        file_dialog::{
            Another, Beside, FileDialog, FileText, Read, Save, Target, TextBox, DISCONNECTED,
        },
    },
    words::size,
};

/// The largest of a skill's other files a dialog shows, in bytes. In a debug
/// build, Kit's text area shows one of 1 MiB in 0.2 s and draws a frame of it
/// in 0.12 s, against 0.04 s for 256 KiB.
const FILE_LIMIT: u64 = 1 << 20;

/// How many of the other files show at once; the rest scroll.
const FILES_SHOWN: usize = 6;

/// Why a new skill can't have a built-in one's name: no session would load it.
pub(super) const BUILT_IN: &str = "A built-in skill has this name. Pick another.";

/// The skill a write replaces: its name, and the revision it sends back;
/// `None` where there is none yet, so a write adds one.
type Replaces = Option<(String, ConfigRevision)>;

/// What else a skill's folder holds, as last read.
#[derive(Default)]
struct Others {
    /// The folder; `None` for a skill rho ships, or one it can't name.
    folder: Option<PathBuf>,
    files: Rc<[SkillFile]>,
    /// Whether there is no text to show or edit, only the other files.
    textless: bool,
}

/// The dialog of `skill`, which is at `place`, as listed for `spot`.
pub(super) fn open_listed(
    spot: &Spot,
    skill: &SkillInfo,
    place: String,
    configured: &Entity<Configured>,
) -> Open {
    let title = match &skill.source {
        SkillSource::BuiltIn => format!("{place} (built in)"),
        _ => place,
    };
    let edits = own(skill).filter(|_| skill.access == SkillAccess::Editable);
    let why = match &skill.status {
        SkillStatus::Skipped { message } => message.clone(),
        _ => "its SKILL.md isn't text".to_owned(),
    };
    let (machine, key) = (spot.machine.clone(), key(spot, skill));
    let configured = configured.clone();
    Rc::new(move |window, cx| {
        let form = Rc::new(SkillForm::new(&machine, &configured));
        let read = read(&form, key.clone(), edits.is_none().then(|| why.clone()));
        let save = edits.clone().map(|skill| -> Save<Replaces> {
            let form = Rc::clone(&form);
            Rc::new(move |over, text, cx| form.save(skill.clone(), over, text, cx))
        });
        let save = save.map(|save| (configured.clone(), save));
        FileDialog {
            ids: "skill-file",
            title: title.clone(),
            read,
            save,
            beside: Some(form),
        }
        .open(window, cx);
    })
}

/// Opens the dialog of a new skill `name`, whose text the user starts from.
/// The text names it from then on, so they may still call it something else.
pub(super) fn open_new(
    machine: &MachineId,
    name: String,
    configured: &Entity<Configured>,
    window: &mut Window,
    cx: &mut App,
) {
    let form = Rc::new(SkillForm {
        adds: Some(name.clone()),
        ..SkillForm::new(machine, configured)
    });
    let text = starter(&name);
    let read: Read<Replaces> = Rc::new(move |_| {
        Some(Task::ready(Ok(FileText {
            text: Some(text.clone()),
            revision: None,
        })))
    });
    let save: Save<Replaces> = {
        let form = Rc::clone(&form);
        Rc::new(move |over, text, cx| {
            let name = form.name(&text);
            // The daemon refuses a name of the user's own, but not this one.
            if is_built_in(form.configured.read(cx), &form.machine, &name) {
                return Err(BUILT_IN.into());
            }
            form.save(new(name), over, text, cx)
        })
    };
    FileDialog {
        ids: "skill-file",
        title: "Add skill".to_owned(),
        read,
        save: Some((configured.clone(), save)),
        beside: Some(form),
    }
    .open(window, cx);
}

/// Where a new skill `name` goes.
fn new(name: String) -> OwnSkill {
    OwnSkill {
        folder: SkillFolder::Agents,
        name,
    }
}

/// Whether `name` is that of a skill rho ships to `machine`, as last read.
fn is_built_in(configured: &Configured, machine: &MachineId, name: &str) -> bool {
    let Some(Answer::Listed(listed)) = configured.reading(machine).map(|it| &it.skills) else {
        return false;
    };
    let mut skills = listed.skills.iter();
    skills.any(|skill| skill.source == SkillSource::BuiltIn && skill.name == name)
}

/// A `SKILL.md` rho loads as `name`, to write over.
fn starter(name: &str) -> String {
    format!(
        "---\nname: {name}\ndescription: What it does, and when to use it.\n---\n\n\
         What the agent should do.\n"
    )
}

/// The name `text`, a `SKILL.md`, gives its skill in its frontmatter, where
/// that is on a line of its own; rho reads the YAML, and says what is wrong
/// with it.
fn named(text: &str) -> Option<&str> {
    let mut lines = text.lines();
    if lines.next()?.trim_end() != "---" {
        return None;
    }
    let name = lines
        .take_while(|line| line.trim_end() != "---")
        .find_map(|line| line.strip_prefix("name:"))?;
    let name = name.split_once(" #").map_or(name, |(name, _)| name);
    let name = name.trim().trim_matches(['"', '\'']);
    (!name.is_empty()).then_some(name)
}

/// Reads skill `key` for `form`'s dialog. One the user can't change has
/// nothing to show without a `SKILL.md` that is text, which `why` then
/// explains.
fn read(form: &SkillForm, key: SkillKey, why: Option<String>) -> Read<Replaces> {
    let (machine, configured) = (form.machine.clone(), form.configured.clone());
    let others = Rc::clone(&form.others);
    Rc::new(move |cx| {
        let read = configured.update(cx, |configured, cx| {
            configured.read_skill(&machine, key.clone(), cx)
        })?;
        let (others, why, name) = (Rc::clone(&others), why.clone(), key.name.clone());
        Some(cx.spawn(async move |_| {
            let found = read.await.map_err(|error| error.to_string())?;
            let Some(found) = found else {
                // The user's own text stays, to be saved as a new skill.
                others.take();
                return Ok(FileText {
                    text: None,
                    revision: None,
                });
            };
            others.replace(Others {
                folder: found.path.as_deref().map(folder),
                files: found.files.into(),
                textless: found.text.is_none() && why.is_some(),
            });
            match (found.text, why) {
                (None, Some(why)) => Err(format!("There's nothing to show: {why}.").into()),
                (text, _) => Ok(FileText {
                    text,
                    revision: Some((name, found.revision)),
                }),
            }
        }))
    })
}

/// The other files, under the text.
struct SkillForm {
    machine: MachineId,
    configured: Entity<Configured>,
    /// The name a new skill has unless its text gives another; `None` when
    /// the dialog edits one, which keeps its name.
    adds: Option<String>,
    others: Rc<RefCell<Others>>,
}

impl SkillForm {
    fn new(machine: &MachineId, configured: &Entity<Configured>) -> Self {
        Self {
            machine: machine.clone(),
            configured: configured.clone(),
            adds: None,
            others: Rc::default(),
        }
    }

    /// The name of the new skill that `text` is.
    fn name(&self, text: &str) -> String {
        let given = named(text).or(self.adds.as_deref());
        given.unwrap_or_default().to_owned()
    }

    fn save(
        &self,
        skill: OwnSkill,
        over: &FileText<Replaces>,
        text: String,
        cx: &mut App,
    ) -> Result<Task<Result<(), Unsaved>>, SharedString> {
        let revision = over.revision.as_ref().map(|(_, revision)| revision.clone());
        self.configured
            .update(cx, |configured, cx| {
                configured.save_skill(&self.machine, skill, revision, text, cx)
            })
            .ok_or_else(|| DISCONNECTED.into())
    }

    /// The other files' names, each opening its file, and sizes.
    fn list(&self, folder: PathBuf, files: Rc<[SkillFile]>, window: &Window) -> AnyElement {
        let (machine, configured) = (self.machine.clone(), self.configured.clone());
        let shown = files.len().min(FILES_SHOWN);
        // A linked skill's folder may be a large one, so only the files in
        // sight are drawn. Kit's own list takes a height for each.
        uniform_list("skill-files", files.len(), move |range, _, cx| {
            let muted = cx.theme().muted_foreground;
            range
                .map(|ix| {
                    let file = &files[ix];
                    let path = file.path.clone();
                    let open = {
                        let (folder, path) = (folder.clone(), path.clone());
                        let (machine, configured) = (machine.clone(), configured.clone());
                        move |window: &mut Window, cx: &mut App| {
                            open_other(&machine, (&folder, path.as_str()), &configured, window, cx);
                        }
                    };
                    let name = Button::new(SharedString::from(format!("skill-other/{path}")))
                        .link()
                        .small()
                        .min_w_0()
                        .accessibility_label(format!("View {path}"))
                        .child(div().min_w_0().truncate().child(path))
                        .on_click(move |_, window, cx| open(window, cx));
                    h_flex()
                        .h(FILE_ROW)
                        .w_full()
                        .gap(space::GROUP)
                        .justify_between()
                        .child(div().flex_1().min_w_0().flex().child(name))
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_sm()
                                .text_color(muted)
                                .child(size(file.size)),
                        )
                })
                .collect()
        })
        .h(FILE_ROW.to_pixels(window.rem_size()) * shown)
        .w_full()
        .into_any_element()
    }
}

/// A row of the other files, as high as a small button.
const FILE_ROW: gpui_kit::Rems = gpui_kit::Rems(1.5);

impl Beside<Replaces> for SkillForm {
    fn field(&self) -> Option<&Entity<gpui_kit::component::input::InputState>> {
        None
    }

    fn focus(&self, _: &App) -> Option<FocusHandle> {
        None
    }

    /// Each read says what else the folder holds, whoever's text is shown.
    fn loaded(&self, _: &FileText<Replaces>, _: &mut Window, _: &mut App) {}

    fn adds(&self) -> bool {
        self.adds.is_some()
    }

    fn edited(&self, _: &App) -> bool {
        false
    }

    fn load_loses(&self, _: &App) -> bool {
        false
    }

    /// The daemon says what is wrong with a text.
    fn ready(&self, _: &str, _: &mut App) -> bool {
        true
    }

    /// A new skill goes where its text says.
    fn target(&self, _: &FileText<Replaces>, text: &str, _: &App) -> Option<Target<Replaces>> {
        self.adds.as_ref()?;
        let skill = new(self.name(text));
        let key = SkillKey {
            workspace: None,
            source: skill.source(),
            name: skill.name,
        };
        Some(Target {
            read: read(self, key, None),
            holds: Rc::new(|_| true),
        })
    }

    fn saved(&self, _: &FileText<Replaces>, _: &mut Window, _: &mut App) {}

    /// Rho renames no skill.
    fn another(&self, over: &FileText<Replaces>, text: &str, _: &App) -> Option<Another<Replaces>> {
        self.adds.as_ref()?;
        let ((saved, _), name) = (over.revision.as_ref()?, self.name(text));
        (*saved != name).then(|| Another {
            saved: saved.clone(),
            adds: name,
            absent: None,
        })
    }

    fn draw(&self, text: TextBox<'_>, window: &mut Window, _: &mut App) -> AnyElement {
        let others = self.others.borrow();
        let files = others
            .folder
            .clone()
            .filter(|_| !others.files.is_empty())
            .map(|folder| {
                v_flex()
                    .w_full()
                    .gap(space::PART)
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Other files"),
                    )
                    .child(self.list(folder, Rc::clone(&others.files), window))
            });
        v_flex()
            .gap(space::GROUP)
            .children((!others.textless).then_some(text.area))
            .children(files)
            .into_any_element()
    }
}

/// Opens the file at `path` of the skill's `folder`, read-only: Settings
/// changes no file of a skill but its `SKILL.md`.
fn open_other(
    machine: &MachineId,
    (folder, path): (&PathBuf, &str),
    configured: &Entity<Configured>,
    window: &mut Window,
    cx: &mut App,
) {
    let title = path.to_owned();
    let file = (folder.clone(), path.to_owned());
    let (machine, configured) = (machine.clone(), configured.clone());
    FileDialog {
        ids: "skill-other",
        title,
        read: Rc::new(move |cx| {
            let read = configured.update(cx, |configured, cx| {
                configured.read_skill_folder_file(&machine, file.clone(), FILE_LIMIT, cx)
            })?;
            Some(cx.spawn(async move |_| {
                let read = read.await.map_err(|error| error.to_string())?;
                Ok(FileText {
                    text: Some(text_of(read)?),
                    revision: (),
                })
            }))
        }),
        save: None::<Save<()>>,
        beside: None,
    }
    .open(window, cx);
}

/// The text of `file`, or why it can't be shown.
fn text_of(file: HostFile) -> Result<String, String> {
    match file {
        HostFile::Bytes(bytes) => match String::from_utf8(bytes) {
            Ok(text) if !text.contains('\0') => Ok(text),
            _ => Err("It isn't text.".to_owned()),
        },
        HostFile::TooLarge => Err(format!(
            "It's over {} MiB, too large to show here.",
            FILE_LIMIT >> 20
        )),
        HostFile::Gone => Err("It isn't there any more, or isn't a file.".to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::{named, starter};

    /// A new skill is saved under the name its text gives, however the user
    /// changed that; a `name:` that isn't the skill's names nothing.
    #[test]
    fn a_new_skill_takes_the_name_in_its_text() {
        for (text, name) in [
            (starter("pdf-tools").as_str(), Some("pdf-tools")),
            ("---\r\nname: 'a-b'\r\n---\r\n", Some("a-b")),
            ("---\ndescription: x\nname: \"b\"\n---", Some("b")),
            ("---\nname: a-b # mine\n---", Some("a-b")),
            ("---\nname: 'a-b' # mine\n---", Some("a-b")),
            ("---\ndescription: x\n---\nname: body\n", None),
            ("---\nmetadata:\n  name: inner\n---\n", None),
            ("name: no-fence\n", None),
            ("---\nname:\n---\n", None),
        ] {
            assert_eq!(named(text), name, "{text:?}");
        }
    }
}
