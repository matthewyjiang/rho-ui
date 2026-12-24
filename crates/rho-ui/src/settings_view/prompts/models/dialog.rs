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
    select::{Select, SelectState},
};
use gpui_kit::{
    div, AnyElement, App, AppContext as _, Context, Entity, FocusHandle, Focusable as _,
    InteractiveElement as _, IntoElement as _, ParentElement as _, SharedString, Styled as _,
    Subscription, Window,
};
use rho_ui_core::{
    agent_settings::ListedModels, ModelPrompt, ModelPromptFile, ModelPromptMode, ModelPromptStatus,
    ModelRef,
};

use super::offers::{Offer, Offers};
use crate::{
    configured::{named_model, Configured, ModelPromptDraft},
    machines::MachineId,
    rho_settings::{Loaded, RhoSettings},
    settings_view::{
        configured::form::{lined, Tried},
        controls::Open,
        file_dialog::{
            Another, Beside, FileDialog, FileText, Read, Save, Target, TextBox, DISCONNECTED,
        },
        prompts::dialogs::form,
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
) -> Open {
    let (machine, configured) = (machine.clone(), configured.clone());
    let rho_settings = rho_settings.clone();
    Rc::new(move |window, cx| {
        let title = match &prompt {
            Some(_) => "Edit prompt",
            None => "Add prompt",
        };
        let file = prompt.as_ref().map(|prompt| prompt.file.clone());
        let form = Rc::new(ModelForm {
            adds: prompt.is_none(),
            machine: machine.clone(),
            configured: configured.clone(),
            fields: cx
                .new(|cx| Fields::new(prompt.as_ref(), machine.clone(), &rho_settings, window, cx)),
        });
        let save: Save<Found> = {
            let form = Rc::clone(&form);
            Rc::new(move |over, text, cx| {
                let fields = form.fields.read(cx);
                let (Some(model), Some(mode)) = (fields.model(cx), fields.mode) else {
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
fn listed(rho_settings: &RhoSettings, machine: &MachineId) -> Vec<Offer> {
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
            let model = ModelRef::new(&listed.model.provider, &listed.model.model);
            Offer::new(model, listed.label.clone())
        })
        .collect()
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
    listed: Vec<Offer>,
    models: Entity<SelectState<Offers>>,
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
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        let opened = Said::by(prompt);
        let listed_now = listed(rho_settings.read(cx), &machine);
        // rho may list its models only after the dialog opened.
        let models_listed =
            cx.observe_in(rho_settings, window, move |this, settings, window, cx| {
                let now = listed(settings.read(cx), &machine);
                if now != this.listed {
                    this.listed = now;
                    this.offer(window, cx);
                }
            });
        let mut fields = Self {
            mode: opened.mode,
            opened: opened.clone(),
            taken: Vec::new(),
            listed: listed_now,
            models: cx.new(|cx| {
                SelectState::new(Offers::new(Vec::new()), None, window, cx).searchable(true)
            }),
            tried: Tried::Not,
            _models_listed: models_listed,
        };
        fields.show(opened, window, cx);
        fields
    }

    /// Shows what the file `said`.
    fn show(&mut self, said: Said, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.mode = said.mode;
        self.opened = said;
        self.offer(window, cx);
        self.models
            .update(cx, |models, cx| match &self.opened.model {
                Some(own) => models.set_selected_value(own, window, cx),
                None => models.set_selected_index(None, window, cx),
            });
    }

    /// Offers the models listed that no other file is for, and always the
    /// file's own and the one picked, which stays picked.
    fn offer(&self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let is_free = |offer: &&Offer| self.taken.iter().all(|(model, _)| *model != offer.model);
        let mut offers: Vec<Offer> = self.listed.iter().filter(is_free).cloned().collect();
        for kept in [self.opened.model.clone(), self.model(cx)]
            .into_iter()
            .flatten()
        {
            if offers.iter().all(|offer| offer.model != kept) {
                offers.push(Offer::new(kept, String::new()));
            }
        }
        self.models.update(cx, |models, cx| {
            models.set_items(Offers::new(offers), window, cx);
        });
        cx.notify();
    }

    fn model(&self, cx: &App) -> Option<ModelRef> {
        self.models.read(cx).selected_value().cloned()
    }

    /// What is wrong with the model; none picked, only once the user tried
    /// to save.
    fn model_problem(&self, cx: &App) -> Option<String> {
        let Some(model) = self.model(cx) else {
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
    configured: Entity<Configured>,
    fields: Entity<Fields>,
}

impl ModelForm {
    fn model_field(&self, text: &TextBox<'_>, cx: &App) -> Field {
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
        let models = Select::new(&fields.models)
            .id("model-prompt-model")
            .accessibility_label("Model")
            .placeholder("Pick a model")
            .search_placeholder("Find a model, or type provider/model")
            .disabled(text.busy);
        let problem = fields.model_problem(cx);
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
        (!fields.opened.fixed).then(|| fields.models.focus_handle(cx))
    }

    /// The model and mode are in the file with the text, so they go with it.
    fn loaded(&self, file: &FileText<Found>, window: &mut Window, cx: &mut App) {
        let Found { prompt, taken } = file.revision.clone();
        self.fields.update(cx, |fields, cx| {
            fields.taken = taken;
            fields.show(Said::by(prompt.as_ref()), window, cx);
        });
    }

    fn adds(&self) -> bool {
        self.adds
    }

    fn edited(&self, cx: &App) -> bool {
        let fields = self.fields.read(cx);
        fields.mode != fields.opened.mode || fields.model(cx) != fields.opened.model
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
        fields.model(cx).is_some() && fields.mode.is_some() && !text.trim().is_empty()
    }

    fn target(&self, over: &FileText<Found>, _: &str, cx: &App) -> Option<Target<Found>> {
        let fields = self.fields.read(cx);
        let (model, mode) = (fields.model(cx)?, fields.mode);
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
    fn saved(&self, file: &FileText<Found>, window: &mut Window, cx: &mut App) {
        let Found { prompt, taken } = file.revision.clone();
        self.fields.update(cx, |fields, cx| {
            let said = Said::by(prompt.as_ref());
            fields.opened = Said {
                fixed: said.fixed && said.model == fields.model(cx),
                ..said
            };
            fields.taken = taken;
            fields.offer(window, cx);
        });
    }

    /// A valid file keeps its model. One opened valid shows that model
    /// fixed, so only a prompt added or repaired here can have landed for
    /// another.
    fn another(&self, over: &FileText<Found>, _: &str, cx: &App) -> Option<Another<Found>> {
        let prompt = over.revision.prompt.as_ref()?;
        let fields = self.fields.read(cx);
        let (saved, model) = (named_model(prompt)?, fields.model(cx)?);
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
        let (model, mode) = (self.model_field(&text, cx), self.mode_field(&text, cx));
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
