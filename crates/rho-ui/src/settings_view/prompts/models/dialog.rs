//! The dialog of one per-model prompt, a [`FileDialog`]. The daemon writes
//! the frontmatter, so it asks for the model, for whether the prompt adds to
//! rho's own instructions or replaces them, and for its text. A valid file
//! keeps its model; a broken one may be given another.

use std::rc::Rc;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    form::{field, Field},
    input::InputState,
    radio::{Radio, RadioGroup},
    Size,
};
use gpui_kit::{
    div, AnyElement, App, AppContext as _, Context, Entity, FocusHandle, InteractiveElement as _,
    IntoElement as _, ParentElement as _, SharedString, Styled as _, Subscription, Window,
};
use rho_ui_core::{
    agent_settings::{ListedModels, ModelSelection},
    ModelPrompt, ModelPromptFile, ModelPromptMode, ModelPromptStatus, ModelRef,
};

use crate::{
    auths::Auths,
    configured::{named_model, Configured, ModelPromptDraft},
    machines::MachineId,
    rho_settings::{Loaded, RhoSettings},
    session_settings::{model_field, Availability, Setting, SettingModels, Takes},
    settings_view::{
        configured::form::{lined, Tried},
        controls::Open,
        file_dialog::{Another, Beside, FileDialog, FileText, Read, Save, Target, TextBox},
        prompts::dialogs::form,
        settle::DISCONNECTED,
    },
};

/// The ways a prompt joins rho's own instructions, each with its choice's
/// element ID and label.
const MODES: [(ModelPromptMode, &str, &str); 2] = [
    (
        ModelPromptMode::Append,
        "model-prompt-append",
        "Add to Rho's instructions",
    ),
    (
        ModelPromptMode::Replace,
        "model-prompt-replace",
        "Replace Rho's instructions",
    ),
];

/// The folder as a read found it.
#[derive(Clone)]
struct Found {
    /// The file a write replaces; `None` where there is none, so a write
    /// adds one.
    prompt: Option<ModelPrompt>,
    /// The models the other files name, each with its file.
    taken: Vec<(ModelRef, String)>,
}

/// Whether the file is as it was: what the others hold, and so whether rho
/// can use this one, doesn't count.
impl PartialEq for Found {
    fn eq(&self, other: &Self) -> bool {
        self.file() == other.file()
    }
}

impl Found {
    fn file(&self) -> Option<ModelPromptFile> {
        let prompt = self.prompt.as_ref()?;
        Some(ModelPromptFile::new(
            prompt.file.clone(),
            prompt.revision.clone(),
        ))
    }
}

/// The dialog of `prompt` on `machine`, or of a new one.
pub(super) fn model_prompt(
    machine: &MachineId,
    prompt: Option<ModelPrompt>,
    configured: &Entity<Configured>,
    rho_settings: &Entity<RhoSettings>,
    auths: &Entity<Auths>,
) -> Open {
    let (machine, configured) = (machine.clone(), configured.clone());
    let (rho_settings, auths) = (rho_settings.clone(), auths.clone());
    Rc::new(move |window, cx| {
        let title = match &prompt {
            Some(_) => "Edit prompt",
            None => "Add prompt",
        };
        let file = prompt.as_ref().map(|prompt| prompt.file.clone());
        let form = Rc::new(ModelForm {
            adds: prompt.is_none(),
            machine: machine.clone(),
            auths: auths.clone(),
            configured: configured.clone(),
            fields: cx.new(|cx| {
                let machine = machine.clone();
                Fields::new(prompt.as_ref(), machine, &rho_settings, cx)
            }),
        });
        let save: Save<Found> = {
            let form = Rc::clone(&form);
            Rc::new(move |over, text, cx| {
                let fields = form.fields.read(cx);
                let (Some(model), Some(mode)) = (fields.model.clone(), fields.mode) else {
                    return Err("Pick a model, and what the prompt does.".into());
                };
                let draft = ModelPromptDraft { model, mode, text };
                let replaces = over.revision.file();
                let write = form.configured.update(cx, |configured, cx| {
                    configured.save_model_prompt(&form.machine, replaces, draft, cx)
                });
                write.ok_or_else(|| DISCONNECTED.into())
            })
        };
        let which = file.map_or(Which::New, Which::File);
        FileDialog {
            ids: "model-prompt-file",
            title: title.to_owned(),
            read: read(&machine, which, &configured),
            save: Some((configured.clone(), save)),
            beside: Some(form),
        }
        .open(window, cx);
    })
}

/// The models `machine`'s rho runs in its own sessions; none while it
/// hasn't listed them, and then one is typed.
fn listed(rho_settings: &RhoSettings, machine: &MachineId) -> Vec<(SharedString, ModelSelection)> {
    let Some(Loaded::Ready(settings)) = rho_settings.loaded(machine) else {
        return Vec::new();
    };
    let ListedModels::Listed(models) = settings.models() else {
        return Vec::new();
    };
    models
        .models
        .iter()
        .map(|listed| {
            let (provider, model) = (&listed.model.provider, &listed.model.model);
            let model = selection(&ModelRef::new(provider, model));
            (listed.label.clone().into(), model)
        })
        .collect()
}

fn selection(model: &ModelRef) -> ModelSelection {
    ModelSelection::Rho {
        provider: model.provider().to_owned(),
        model: model.model().to_owned(),
    }
}

/// Which file a read is for; it says what the others name too.
#[derive(Clone)]
enum Which {
    /// None yet.
    New,
    File(String),
    /// The one rho uses for a model: it names a new file itself.
    For(ModelRef),
}

impl Which {
    fn is(&self, prompt: &ModelPrompt) -> bool {
        match self {
            Self::New => false,
            Self::File(file) => prompt.file == *file,
            Self::For(model) => is_used(prompt) && named_model(prompt).as_ref() == Some(model),
        }
    }
}

/// Whether sessions use `prompt`, which a file that is broken, or one of two
/// for a model, may look like but for this.
fn is_used(prompt: &ModelPrompt) -> bool {
    matches!(prompt.status, ModelPromptStatus::Used)
}

/// Reads per-model prompt `which` of `machine`.
fn read(machine: &MachineId, which: Which, configured: &Entity<Configured>) -> Read<Found> {
    let (machine, configured) = (machine.clone(), configured.clone());
    Rc::new(move |cx| {
        let which = which.clone();
        let file = match &which {
            Which::File(file) => Some(file.clone()),
            Which::New | Which::For(_) => None,
        };
        let read = configured.update(cx, |configured, cx| {
            configured.read_model_prompts(&machine, file, cx)
        })?;
        Some(cx.spawn(async move |_| {
            let prompts = read.await.map_err(|error| error.to_string())?;
            let (own, others): (Vec<_>, Vec<_>) =
                prompts.into_iter().partition(|prompt| which.is(prompt));
            let prompt = own.into_iter().next();
            let text = match &prompt {
                Some(prompt) => Some(prompt.text.clone().ok_or_else(|| unreadable(prompt))?),
                None => None,
            };
            let taken = others
                .into_iter()
                .filter_map(|prompt| Some((named_model(&prompt)?, prompt.file)))
                .collect();
            Ok(FileText {
                text,
                revision: Found { prompt, taken },
            })
        }))
    })
}

/// Why `prompt`, listed without its text, can't be edited.
fn unreadable(prompt: &ModelPrompt) -> SharedString {
    match &prompt.status {
        ModelPromptStatus::Invalid { message } => message.clone().into(),
        _ => format!("{} isn't UTF-8 text.", prompt.file).into(),
    }
}

/// What a file says besides its text.
#[derive(Clone)]
struct Said {
    model: Option<ModelRef>,
    /// `None` when it says none this rho-ui knows, and then the user picks.
    mode: Option<ModelPromptMode>,
    /// Whether the file keeps its model, as a valid one does.
    fixed: bool,
}

impl Said {
    /// What `prompt` says; a new one is added to rho's instructions, as rho
    /// takes a file that doesn't say.
    fn by(prompt: Option<&ModelPrompt>) -> Self {
        let Some(prompt) = prompt else {
            return Self {
                model: None,
                mode: Some(ModelPromptMode::Append),
                fixed: false,
            };
        };
        let model = named_model(prompt);
        let invalid = matches!(prompt.status, ModelPromptStatus::Invalid { .. });
        Self {
            fixed: model.is_some() && !invalid,
            model,
            mode: prompt
                .mode
                .filter(|mode| MODES.iter().any(|(known, ..)| known == mode)),
        }
    }
}

/// What the user chose, and from what.
struct Fields {
    /// The file as it was read.
    opened: Said,
    /// The models of the other files, as they were read with it.
    taken: Vec<(ModelRef, String)>,
    /// The models rho lists.
    listed: Vec<(SharedString, ModelSelection)>,
    model: Option<ModelRef>,
    /// The model field's button.
    button: FocusHandle,
    mode: Option<ModelPromptMode>,
    /// Whether the user tried to save, after which a field left empty says
    /// so too.
    tried: Tried,
    _models_listed: Subscription,
}

impl Fields {
    fn new(
        prompt: Option<&ModelPrompt>,
        machine: MachineId,
        rho_settings: &Entity<RhoSettings>,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        let opened = Said::by(prompt);
        let listed_now = listed(rho_settings.read(cx), &machine);
        // rho may list its models only after the dialog opened.
        let models_listed = cx.observe(rho_settings, move |this, settings, cx| {
            let now = listed(settings.read(cx), &machine);
            if now != this.listed {
                this.listed = now;
                cx.notify();
            }
        });
        Self {
            mode: opened.mode,
            taken: Vec::new(),
            listed: listed_now,
            model: opened.model.clone(),
            button: cx.focus_handle(),
            tried: Tried::Not,
            opened,
            _models_listed: models_listed,
        }
    }

    /// Shows what the file `said`.
    fn show(&mut self, said: Said) {
        self.mode = said.mode;
        self.model.clone_from(&said.model);
        self.opened = said;
    }

    /// The models listed that no other file is for, and always the file's
    /// own and the one picked.
    fn offers(&self) -> SettingModels {
        let taken: Vec<_> = (self.taken.iter().map(|(model, _)| selection(model))).collect();
        let free = self
            .listed
            .iter()
            .filter(|(_, model)| !taken.contains(model));
        let mut offers = SettingModels {
            clear: None,
            models: free.cloned().collect(),
            current: self.model.as_ref().map(selection),
            takes: Takes::Typed,
        };
        offers.keep(self.opened.model.as_ref().map(selection));
        offers.keep(offers.current.clone());
        offers
    }

    /// What is wrong with the model; none picked, only once the user tried
    /// to save.
    fn model_problem(&self) -> Option<String> {
        let Some(model) = self.model.clone() else {
            return (self.tried == Tried::Yes).then(|| "Pick a model.".to_owned());
        };
        let (_, file) = self.taken.iter().find(|(taken, _)| *taken == model)?;
        Some(format!("{file} is for this model. Pick another."))
    }
}

/// A prompt's model and mode, beside its text.
struct ModelForm {
    adds: bool,
    machine: MachineId,
    auths: Entity<Auths>,
    configured: Entity<Configured>,
    fields: Entity<Fields>,
}

impl ModelForm {
    fn model_field(&self, text: &TextBox<'_>, window: &mut Window, cx: &mut App) -> Field {
        let field = field().label("Model");
        let fields = self.fields.read(cx);
        if let Some(model) = fields.opened.model.as_ref().filter(|_| fields.opened.fixed) {
            return field.child(
                div()
                    .id("model-prompt-model")
                    .test_support()
                    .text_sm()
                    .child(model.to_string()),
            );
        }
        let picks = self.fields.clone();
        let setting = Setting {
            id: "model-prompt-model".into(),
            label: "Model".into(),
            unset: "Pick a model",
            size: Size::Medium,
            availability: if text.busy {
                Availability::Disabled
            } else {
                Availability::Enabled
            },
            models: fields.offers(),
            pick: Rc::new(move |model, cx| {
                picks.update(cx, |fields, cx| {
                    fields.model = match model {
                        Some(ModelSelection::Rho { provider, model }) => {
                            Some(ModelRef::new(provider, model))
                        }
                        _ => None,
                    };
                    cx.notify();
                });
            }),
            focus: Some(fields.button.clone()),
        };
        let problem = fields.model_problem();
        let models = model_field(&setting, &self.auths, &self.machine, window, cx);
        lined(field.child(models), problem, "model-prompt-model-line")
    }

    fn mode_field(&self, text: &TextBox<'_>, cx: &App) -> Field {
        let Fields { mode, tried, .. } = self.fields.read(cx);
        let selected = MODES.iter().position(|(it, ..)| Some(*it) == *mode);
        let fields = self.fields.clone();
        let modes = RadioGroup::horizontal("model-prompt-mode")
            .selected_index(selected)
            .disabled(text.busy)
            .children(MODES.map(|(_, id, label)| Radio::new(id).label(label)))
            .on_click(move |ix: &usize, _, cx| {
                let picked = MODES.get(*ix).map(|(mode, ..)| *mode);
                fields.update(cx, |fields, cx| {
                    fields.mode = picked;
                    cx.notify();
                });
            });
        let missing = mode.is_none() && *tried == Tried::Yes;
        let problem = missing.then(|| "Pick one.".to_owned());
        lined(
            field().label("Use").child(modes),
            problem,
            "model-prompt-mode-line",
        )
    }
}

impl Beside<Found> for ModelForm {
    fn field(&self) -> Option<&Entity<InputState>> {
        None
    }

    fn focus(&self, cx: &App) -> Option<FocusHandle> {
        let fields = self.fields.read(cx);
        (!fields.opened.fixed).then(|| fields.button.clone())
    }

    /// The model and mode are in the file with the text, so they go with it.
    fn loaded(&self, file: &FileText<Found>, _: &mut Window, cx: &mut App) {
        let Found { prompt, taken } = file.revision.clone();
        self.fields.update(cx, |fields, cx| {
            fields.taken = taken;
            fields.show(Said::by(prompt.as_ref()));
            cx.notify();
        });
    }

    fn adds(&self) -> bool {
        self.adds
    }

    fn edited(&self, cx: &App) -> bool {
        let fields = self.fields.read(cx);
        fields.mode != fields.opened.mode || fields.model != fields.opened.model
    }

    fn load_loses(&self, cx: &App) -> bool {
        self.edited(cx)
    }

    /// A model another file is for goes to the daemon all the same, which
    /// refuses it unless that file is gone by now.
    fn ready(&self, text: &str, cx: &mut App) -> bool {
        self.fields.update(cx, |fields, cx| {
            fields.tried = Tried::Yes;
            cx.notify();
        });
        let fields = self.fields.read(cx);
        fields.model.is_some() && fields.mode.is_some() && !text.trim().is_empty()
    }

    fn target(&self, over: &FileText<Found>, _: &str, cx: &App) -> Option<Target<Found>> {
        let fields = self.fields.read(cx);
        let (model, mode) = (fields.model.clone()?, fields.mode);
        let which = match &over.revision.prompt {
            Some(prompt) => Which::File(prompt.file.clone()),
            None => Which::For(model.clone()),
        };
        Some(Target {
            read: read(&self.machine, which, &self.configured),
            holds: Rc::new(move |now| {
                now.prompt.as_ref().is_some_and(|now| {
                    is_used(now) && named_model(now).as_ref() == Some(&model) && now.mode == mode
                })
            }),
        })
    }

    /// The file keeps its model from now on, unless the user has picked
    /// another since, for a prompt of its own.
    fn saved(&self, file: &FileText<Found>, _: &mut Window, cx: &mut App) {
        let Found { prompt, taken } = file.revision.clone();
        self.fields.update(cx, |fields, cx| {
            let said = Said::by(prompt.as_ref());
            fields.opened = Said {
                fixed: said.fixed && said.model == fields.model,
                ..said
            };
            fields.taken = taken;
            cx.notify();
        });
    }

    /// A valid file keeps its model. One opened valid shows that model
    /// fixed, so only a prompt added or repaired here can have landed for
    /// another.
    fn another(&self, over: &FileText<Found>, _: &str, cx: &App) -> Option<Another<Found>> {
        let prompt = over.revision.prompt.as_ref()?;
        let fields = self.fields.read(cx);
        let (saved, model) = (named_model(prompt)?, fields.model.clone()?);
        (!fields.opened.fixed && is_used(prompt) && saved != model).then(|| Another {
            saved: format!("the prompt for {saved}"),
            adds: format!("one for {model}"),
            absent: Found {
                prompt: None,
                taken: over.revision.taken.clone(),
            },
        })
    }

    fn draw(&self, text: TextBox<'_>, window: &mut Window, cx: &mut App) -> AnyElement {
        let (model, mode) = (
            self.model_field(&text, window, cx),
            self.mode_field(&text, cx),
        );
        let tried = self.fields.read(cx).tried == Tried::Yes;
        let missing = tried && text.text.trim().is_empty();
        let prompt = lined(
            field().label("Prompt").items_start().child(text.area),
            missing.then(|| "Write the prompt.".to_owned()),
            "model-prompt-text-line",
        );
        form(window)
            .child(model)
            .child(mode)
            .child(prompt)
            .into_any_element()
    }
}
