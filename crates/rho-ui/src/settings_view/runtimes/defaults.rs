//! The selected runtime's defaults. Opening another detail drops the old
//! editor; an in-flight save still completes on the machine it started on.
use super::super::{
    described, nothing,
    rho::choices::{self, Choice, Layout},
};
use super::{Agent, Presence, Section, SettingsView};
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    setting::{SettingField, SettingItem},
    Sizable as _,
};
use gpui_kit::{App, AppContext as _, Context, Entity, SharedString, Subscription};
use rho_ui_core::{Daemon, Runtime, RuntimeDefaults, RuntimeModels};

pub(in crate::settings_view) struct Detail {
    pub(in crate::settings_view) runtime: Runtime,
    editor: Option<(Entity<Editor>, Subscription)>,
}

impl Detail {
    pub(super) fn new(runtime: Runtime) -> Self {
        Self {
            runtime,
            editor: None,
        }
    }

    pub(super) fn defaults(
        &mut self,
        agent: &Agent,
        daemon: Daemon,
        cx: &mut Context<'_, SettingsView>,
    ) -> Option<Section> {
        if !agent.defaults || agent.presence != Presence::Found {
            self.editor = None;
            return None;
        }
        if self
            .editor
            .as_ref()
            .is_none_or(|(editor, _)| !editor.read(cx).daemon.is_same_connection(&daemon))
        {
            let editor = cx.new(|cx| {
                let mut editor = Editor {
                    daemon,
                    runtime: self.runtime,
                    state: State::Loading,
                };
                editor.load(cx);
                editor
            });
            let subscription = cx.observe(&editor, |_, _, cx| cx.notify());
            self.editor = Some((editor, subscription));
        }
        self.editor
            .as_ref()
            .map(|(editor, _)| Editor::section(editor, &agent.name, cx))
    }
}

struct Editor {
    daemon: Daemon,
    runtime: Runtime,
    state: State,
}

enum State {
    Loading,
    Ready(Box<RuntimeDefaults>),
    Failed(String),
}

#[derive(Clone)]
enum Field {
    Model,
    Option(String),
}

impl Editor {
    fn load(&mut self, cx: &mut Context<'_, Self>) {
        let daemon = self.daemon.clone();
        let runtime = self.runtime;
        self.state = State::Loading;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let read = daemon.runtime_defaults(runtime).await;
            let _ = this.update(cx, |this, cx| {
                this.state = match read {
                    Ok(read) => State::Ready(Box::new(read)),
                    Err(error) => State::Failed(error.to_string()),
                };
                cx.notify();
            });
        })
        .detach();
    }

    fn pick(&mut self, field: &Field, value: &str, cx: &mut Context<'_, Self>) {
        let State::Ready(read) = &self.state else {
            return;
        };
        let mut model = read.model().cloned();
        let mut options = read.options().clone();
        match field {
            Field::Model if value.is_empty() => model = None,
            Field::Model => {
                let RuntimeModels::Listed { models, .. } = read.info.models() else {
                    return;
                };
                let Some(choice) = models
                    .iter()
                    .find(|choice| choice.model().to_string() == value)
                else {
                    return;
                };
                model = Some(choice.model().clone());
            }
            Field::Option(id) if value.is_empty() => {
                options.remove(id);
            }
            Field::Option(id) => {
                options.insert(id.clone(), value.to_owned());
            }
        }
        if read.model() == model.as_ref() && read.options() == &options {
            return;
        }
        let State::Ready(read) = std::mem::replace(&mut self.state, State::Loading) else {
            unreachable!()
        };
        let daemon = self.daemon.clone();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = read.save(&daemon, model, options).await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(()) => this.load(cx),
                Err(error) => {
                    this.state = State::Failed(error.to_string());
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn section(editor: &Entity<Self>, name: &str, cx: &App) -> Section {
        let section = Section::named("New sessions");
        let read = match &editor.read(cx).state {
            State::Loading => return section.reading().item(nothing("Loading…")),
            State::Failed(why) => {
                let editor = editor.downgrade();
                let field = SettingField::<SharedString>::render(move |options, _, _| {
                    let editor = editor.clone();
                    Button::new("runtime-defaults-refresh")
                        .outline()
                        .label("Refresh")
                        .with_size(options.size())
                        .on_click(move |_, _, cx| {
                            let _ = editor.update(cx, Self::load);
                        })
                });
                return section.item(SettingItem::new(why.clone(), field));
            }
            State::Ready(read) => read,
        };
        let mut rows = Vec::new();
        let listed = read.info.models();
        if let RuntimeModels::Listed { models, .. } = listed {
            let items = models
                .iter()
                .filter(|choice| choice.model().model() != "default")
                .map(|choice| Choice {
                    value: choice.model().to_string().into(),
                    label: choice.label().to_owned().into(),
                })
                .collect();
            rows.push(row(
                editor,
                name,
                Field::Model,
                "Model",
                read.model()
                    .filter(|model| model.model() != "default")
                    .map(ToString::to_string),
                items,
            ));
        }
        for option in read.info.options() {
            let items = option
                .values
                .iter()
                .map(|v| Choice {
                    value: v.value.clone().into(),
                    label: v.name.clone().into(),
                })
                .collect();
            rows.push(row(
                editor,
                name,
                Field::Option(option.id.clone()),
                &option.name,
                read.options().get(&option.id).cloned(),
                items,
            ));
        }
        if rows.is_empty() {
            rows.push(nothing(format!(
                "Models and options appear here after your first session with {name}."
            )));
        }
        section.items(rows)
    }
}

fn row(
    editor: &Entity<Editor>,
    name: &str,
    field: Field,
    label: &str,
    saved: Option<String>,
    mut items: Vec<Choice>,
) -> SettingItem {
    let id = match &field {
        Field::Model => "runtime-default-model".to_owned(),
        Field::Option(id) => format!("runtime-default-option-{id}"),
    };
    let mut current: SharedString = saved.unwrap_or_default().into();
    items.insert(
        0,
        Choice {
            value: "".into(),
            label: format!("{name} default").into(),
        },
    );
    let note = (!items.iter().any(|item| item.value == current)).then(|| {
        let note = format!("{current} is no longer available. New sessions use {name}'s default.");
        current = "".into();
        note
    });
    let weak = editor.downgrade();
    let picker = choices::field(
        id.into(),
        label.to_owned().into(),
        &editor.entity_id(),
        items,
        Some((current, Layout::Search)),
        move |value, _, cx| {
            let _ = weak.update(cx, |editor, cx| editor.pick(&field, value, cx));
        },
    );
    described(SettingItem::new(label.to_owned(), picker), note)
}
