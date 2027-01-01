//! The selected runtime's defaults. Opening another detail drops the old
//! editor; an in-flight save still completes on the machine it started on.
mod picker;
use super::super::{described, nothing};
use super::{Agent, Presence, Section, SettingsView};
use gpui_kit::component::{
    button::Button,
    setting::{SettingField, SettingItem},
    Sizable as _,
};
use gpui_kit::{App, AppContext as _, Context, Entity, SharedString, Subscription};
use picker::Choice;
use rho_ui_core::{Daemon, ModelRef, Runtime, RuntimeDefaults, RuntimeModels};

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

#[derive(Clone, PartialEq)]
enum Pick {
    Model(Option<ModelRef>),
    Option(String, Option<String>),
}

impl Pick {
    fn id(&self) -> SharedString {
        match self {
            Self::Model(_) => "runtime-default-model".into(),
            Self::Option(id, _) => format!("runtime-default-option-{id}").into(),
        }
    }
}

impl Editor {
    fn load(&mut self, cx: &mut Context<'_, Self>) {
        let daemon = self.daemon.clone();
        let runtime = self.runtime;
        self.state = State::Loading;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let read = daemon.runtime_defaults(runtime).await;
            let _ = this.update(cx, |this, cx| this.finish(read, cx));
        })
        .detach();
    }

    fn finish(
        &mut self,
        result: Result<RuntimeDefaults, rho_ui_core::DaemonError>,
        cx: &mut Context<'_, Self>,
    ) {
        self.state = match result {
            Ok(defaults) => State::Ready(Box::new(defaults)),
            Err(err) => State::Failed(err.to_string()),
        };
        cx.notify();
    }

    fn pick(&mut self, pick: &Pick, cx: &mut Context<'_, Self>) {
        let State::Ready(read) = &self.state else {
            return;
        };
        let mut model = read.model().cloned();
        let mut options = read.options().clone();
        match pick {
            Pick::Model(choice) => model.clone_from(choice),
            Pick::Option(id, None) => {
                options.remove(id);
            }
            Pick::Option(id, Some(value)) => {
                options.insert(id.clone(), value.clone());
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
            let _ = this.update(cx, |this, cx| this.finish(result, cx));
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
        if let RuntimeModels::Listed { models, default } = listed {
            let vendor = models.iter().find(|choice| choice.model() == default);
            let alias = vendor
                .filter(|choice| choice.label() == "Default")
                .map(rho_ui_core::ModelChoice::model);
            let mut items = vec![Choice::default_for(
                Pick::Model(None),
                vendor.map(rho_ui_core::ModelChoice::label),
            )];
            items.extend(
                models
                    .iter()
                    .filter(|choice| Some(choice.model()) != alias)
                    .map(|choice| {
                        Choice::new(Pick::Model(Some(choice.model().clone())), choice.label())
                    }),
            );
            let saved = read.model().filter(|model| Some(*model) != alias);
            rows.push(row(
                editor,
                name,
                "Model",
                &Pick::Model(saved.cloned()),
                items,
            ));
        } else if let Some(saved) = read.model() {
            rows.push(saved_row(editor, Pick::Model(None), "Model", saved.model()));
        }
        for option in read.info.options() {
            let pick = |choice| Pick::Option(option.id.clone(), choice);
            let vendor = option.values.iter().find(|v| v.value == option.default);
            let mut items = vec![Choice::default_for(
                pick(None),
                vendor.map(|v| v.name.as_str()),
            )];
            items.extend(
                option
                    .values
                    .iter()
                    .map(|v| Choice::new(pick(Some(v.value.clone())), &v.name)),
            );
            rows.push(row(
                editor,
                name,
                &option.name,
                &pick(read.options().get(&option.id).cloned()),
                items,
            ));
        }
        for (id, value) in read.options() {
            if !read.info.options().iter().any(|option| option.id == *id) {
                rows.push(saved_row(editor, Pick::Option(id.clone(), None), id, value));
            }
        }
        if rows.is_empty() {
            rows.push(nothing(format!(
                "Models and options appear here after your first session with {name}."
            )));
        }
        if matches!(listed, RuntimeModels::Unlisted)
            && read.info.options().is_empty()
            && (read.model().is_some() || !read.options().is_empty())
        {
            rows.push(nothing(format!(
                "Other choices appear after your first session with {name}."
            )));
        }
        section.items(rows)
    }
}

fn saved_row(editor: &Entity<Editor>, field: Pick, label: &str, saved: &str) -> SettingItem {
    let weak = editor.downgrade();
    let reset = SettingField::<SharedString>::render(move |options, _, _| {
        let weak = weak.clone();
        let field = field.clone();
        Button::new(format!("{}-reset", field.id()))
            .outline()
            .label("Reset")
            .with_size(options.size())
            .on_click(move |_, _, cx| {
                let _ = weak.update(cx, |editor, cx| editor.pick(&field, cx));
            })
    });
    SettingItem::new(label.to_owned(), reset).description(saved.to_owned())
}

fn row(
    editor: &Entity<Editor>,
    name: &str,
    label: &str,
    saved: &Pick,
    items: Vec<Choice>,
) -> SettingItem {
    let selected = items.iter().position(|item| &item.pick == saved);
    let stale = match saved {
        Pick::Model(Some(model)) => Some(model.model()),
        Pick::Option(_, Some(value)) => Some(value.as_str()),
        _ => None,
    };
    let note = stale
        .filter(|_| selected.is_none())
        .map(|old| format!("{old} is no longer available. New sessions use {name}'s default."));
    let picker = picker::field(
        editor,
        saved.id(),
        label.to_owned().into(),
        items,
        selected.unwrap_or_default(),
    );
    described(SettingItem::new(label.to_owned(), picker), note)
}
