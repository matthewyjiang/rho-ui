//! The Prompts page's dialogs, each a [`FileDialog`]: the global
//! instructions as text, a prompt template with its name, which a save adds,
//! edits or renames, and one of `config.toml`'s, read-only. A per-model
//! prompt's is in [`super::models`].

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gpui_kit::component::{
    form::{field, h_form, v_form, Form},
    input::{Input, InputState},
    ActiveTheme as _,
};
use gpui_kit::{
    div, AnyElement, App, AppContext as _, Entity, FocusHandle, Focusable as _, IntoElement as _,
    ParentElement as _, Styled as _, Task, Window,
};
use rho_ui_core::{PromptTemplate, PromptTemplateFile, PromptTemplateSource};

use crate::{
    configured::{Answer, Configured},
    machines::MachineId,
    settings_view::configured::form::{lined, Tried},
    settings_view::controls::Open,
    settings_view::file_dialog::{Beside, FileDialog, FileText, Read, Save, Target, TextBox},
    settings_view::settle::DISCONNECTED,
};

/// The width of a form's labels, in rems, as the hook form's.
const LABEL_REMS: f32 = 6.;

/// The window's width, in rems, under which the labels stand over their
/// fields: beside them, they would leave the text under 40 characters.
const STACKED_REMS: f32 = 30.;

/// The global instructions of `machine`, at `title`.
pub(super) fn instructions(
    machine: &MachineId,
    title: String,
    configured: &Entity<Configured>,
) -> Open {
    let read: Read = {
        let (machine, configured) = (machine.clone(), configured.clone());
        Rc::new(move |cx| {
            let read = configured.update(cx, |configured, cx| {
                configured.read_instructions(&machine, cx)
            })?;
            Some(cx.spawn(async move |_| match read.await {
                Ok(read) => Ok(FileText {
                    text: read.text,
                    revision: read.revision,
                }),
                Err(error) => Err(error.to_string().into()),
            }))
        })
    };
    let save: Save = {
        let (machine, configured) = (machine.clone(), configured.clone());
        Rc::new(move |over, text, cx| {
            let revision = over.revision.clone();
            let saved = configured.update(cx, |configured, cx| {
                configured.save_instructions(&machine, revision, text, cx)
            });
            saved.ok_or_else(|| DISCONNECTED.into())
        })
    };
    let configured = configured.clone();
    Rc::new(move |window, cx| {
        FileDialog {
            ids: "instructions-file",
            title: title.clone(),
            read: Rc::clone(&read),
            save: Some((configured.clone(), Rc::clone(&save))),
            beside: None,
        }
        .open(window, cx);
    })
}

/// Which template a dialog writes.
#[derive(Clone)]
pub(super) enum Template {
    New,
    /// The one in `file`, named `name` by it.
    File {
        file: String,
        name: String,
    },
}

/// `template` of `machine`.
pub(super) fn template(
    machine: &MachineId,
    template: Template,
    configured: &Entity<Configured>,
) -> Open {
    let (machine, configured) = (machine.clone(), configured.clone());
    Rc::new(move |window, cx| {
        let (title, file, name) = match template.clone() {
            Template::New => ("Add template", None, String::new()),
            Template::File { file, name } => ("Edit template", Some(file), name),
        };
        let mut taken = files(configured.read(cx), &machine);
        taken.retain(|it| Some(it) != file.as_ref());
        let form = Rc::new(TemplateForm {
            name: cx.new(|cx| InputState::new(window, cx).default_value(name.clone())),
            machine: machine.clone(),
            configured: configured.clone(),
            opened: RefCell::new(name),
            taken,
            tried: Cell::new(Tried::Not),
        });
        let save: Save<Replaces> = {
            let (name, machine) = (form.name.clone(), machine.clone());
            let configured = configured.clone();
            Rc::new(move |over, text, cx| {
                let content = (name.read(cx).value().trim().to_owned(), text);
                let replaces = over.revision.clone();
                let write = configured.update(cx, |configured, cx| {
                    configured.save_template(&machine, replaces, content, cx)
                });
                write.ok_or_else(|| DISCONNECTED.into())
            })
        };
        FileDialog {
            ids: "prompt-file",
            title: title.to_owned(),
            read: read(&machine, file, None, &configured),
            save: Some((configured.clone(), save)),
            beside: Some(form),
        }
        .open(window, cx);
    })
}

/// The files in `machine`'s folder of templates, as last read.
fn files(configured: &Configured, machine: &MachineId) -> Vec<String> {
    let read = configured.reading(machine).map(|reading| &reading.prompts);
    let Some(Answer::Listed(listed)) = read else {
        return Vec::new();
    };
    let file = |template: &PromptTemplate| match &template.source {
        PromptTemplateSource::File { file, .. } => Some(file.clone()),
        _ => None,
    };
    listed.templates.iter().filter_map(file).collect()
}

/// A template's file as a write replaces it; `None` where there is none, so
/// a write adds one.
type Replaces = Option<PromptTemplateFile>;

/// Reads template `file`, or the one called `name` where that isn't there; a
/// new one has neither, and nothing to read.
fn read(
    machine: &MachineId,
    file: Option<String>,
    name: Option<String>,
    configured: &Entity<Configured>,
) -> Read<Replaces> {
    let (machine, configured) = (machine.clone(), configured.clone());
    Rc::new(move |cx| {
        let absent = FileText {
            text: None,
            revision: None,
        };
        if file.is_none() && name.is_none() {
            return Some(Task::ready(Ok(absent)));
        }
        let read = configured.update(cx, |configured, cx| {
            configured.read_template(&machine, file.clone(), name.clone(), cx)
        })?;
        Some(cx.spawn(async move |_| {
            let found = read.await.map_err(|error| error.to_string())?;
            let Some(found) = found else {
                return Ok(absent);
            };
            let PromptTemplateSource::File { file, revision, .. } = found.source else {
                return Ok(absent);
            };
            if found.text.is_none() {
                return Err(format!("{file} isn't UTF-8 text.").into());
            }
            Ok(FileText {
                text: found.text,
                revision: Some(PromptTemplateFile::new(file, revision)),
            })
        }))
    })
}

/// `text`, a template rho-ui can't change, titled `title`.
pub(super) fn view(title: String, text: String) -> Open {
    Rc::new(move |window, cx| {
        let text = text.clone();
        FileDialog {
            ids: "prompt-view",
            title: title.clone(),
            read: Rc::new(move |_| {
                Some(Task::ready(Ok(FileText {
                    text: Some(text.clone()),
                    revision: (),
                })))
            }),
            save: None,
            beside: None,
        }
        .open(window, cx);
    })
}

/// A template's name, beside its text.
struct TemplateForm {
    name: Entity<InputState>,
    machine: MachineId,
    configured: Entity<Configured>,
    /// The name of the file the dialog edits; empty for a new template.
    opened: RefCell<String>,
    /// The folder's other files.
    taken: Vec<String>,
    /// Whether the user tried to save, after which a field left empty says
    /// so too.
    tried: Cell<Tried>,
}

/// The name rho gives the template in `file`.
fn named(file: &PromptTemplateFile) -> &str {
    let name = file.file.rsplit_once('.');
    name.map_or(&*file.file, |(name, _)| name)
}

impl TemplateForm {
    /// What is wrong with the name; one left empty, only once the user
    /// tried to save.
    fn name_problem(&self, cx: &App) -> Option<String> {
        let name = self.name.read(cx).value();
        let name = name.trim();
        if name.is_empty() {
            return (self.tried.get() == Tried::Yes).then(|| "Name it.".to_owned());
        }
        let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_');
        if !name.chars().all(plain) {
            return Some("Letters, numbers, - and _ only.".to_owned());
        }
        // Another file may share the name it has already, which rho allows.
        if name == *self.opened.borrow() {
            return None;
        }
        let taken = self.taken.iter().find(|file| {
            file.rsplit_once('.')
                .is_some_and(|(other, _)| other.eq_ignore_ascii_case(name))
        })?;
        Some(format!("{taken} has this name. Pick another."))
    }

    fn text_problem(text: &str) -> Option<&'static str> {
        text.trim().is_empty().then_some("Write the prompt.")
    }
}

impl Beside<Replaces> for TemplateForm {
    fn field(&self) -> Option<&Entity<InputState>> {
        Some(&self.name)
    }

    fn focus(&self, cx: &App) -> Option<FocusHandle> {
        Some(self.name.focus_handle(cx))
    }

    /// The name typed stays; one that isn't the file's renames it.
    fn loaded(&self, file: &FileText<Replaces>, window: &mut Window, cx: &mut App) {
        self.saved(file, window, cx);
    }

    fn adds(&self) -> bool {
        self.opened.borrow().is_empty()
    }

    fn edited(&self, cx: &App) -> bool {
        self.name.read(cx).value().trim() != *self.opened.borrow()
    }

    fn load_loses(&self, _: &App) -> bool {
        false
    }

    fn ready(&self, text: &str, cx: &mut App) -> bool {
        self.tried.set(Tried::Yes);
        self.name_problem(cx).is_none() && Self::text_problem(text).is_none()
    }

    /// A new name moves the file.
    fn target(&self, over: &FileText<Replaces>, _: &str, cx: &App) -> Option<Target<Replaces>> {
        let name = self.name.read(cx).value().trim().to_owned();
        let file = over.revision.as_ref().map(|it| it.file.clone());
        Some(Target {
            read: read(&self.machine, file, Some(name.clone()), &self.configured),
            holds: Rc::new(move |now| now.as_ref().is_some_and(|it| named(it) == name)),
        })
    }

    fn saved(&self, file: &FileText<Replaces>, _: &mut Window, _: &mut App) {
        if let Some(file) = &file.revision {
            self.opened.replace(named(file).to_owned());
        }
    }

    fn draw(&self, text: TextBox<'_>, window: &mut Window, cx: &mut App) -> AnyElement {
        let TextBox { area, text, busy } = text;
        let prefix = div()
            .text_color(cx.theme().muted_foreground)
            .child("/prompt:");
        let name = field().label("Name").child(
            Input::new(&self.name)
                .id("prompt-name")
                .aria_label("Name")
                .prefix(prefix)
                .disabled(busy),
        );
        let name = lined(name, self.name_problem(cx), "prompt-name-line");
        let problem = Self::text_problem(text).filter(|_| self.tried.get() == Tried::Yes);
        let prompt = field().label("Prompt").items_start().child(area);
        let prompt = match problem {
            Some(problem) => lined(prompt, Some(problem.to_owned()), "prompt-text-line"),
            None => prompt.description("$1, $2 take one argument each. $ARGUMENTS takes them all."),
        };
        form(window).child(name).child(prompt).into_any_element()
    }
}

/// A dialog's form, its labels over their fields where the window is narrow.
pub(in crate::settings_view) fn form(window: &Window) -> Form {
    let rem = window.rem_size();
    if window.viewport_size().width < rem * STACKED_REMS {
        v_form()
    } else {
        h_form().label_width(rem * LABEL_REMS)
    }
}
