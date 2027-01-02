use super::super::{
    nothing,
    rho::{choices, Control},
    CONTROL_REMS,
};
use super::{
    message, path_row, problem,
    review::{permissions, CHECKS, CHECKS_VALUE, CONNECTS, FILE},
    ExtensionEntry, ExtensionWrite, Section, Status, Target,
};
use crate::{
    design::{space, FIELD, TOOL},
    typed::{textarea, waits_while, OnRestart, Waits},
};
use gpui_kit::component::{
    button::Button,
    input::{Input, InputEvent, InputState, TextareaState},
    setting::{SettingField, SettingItem},
    switch::Switch,
    v_flex, ActiveTheme as _, Disableable as _, Sizable as _,
};
use gpui_kit::{
    div, rems, App, AppContext as _, IntoElement as _, ParentElement as _, SharedString,
    Styled as _,
};
use rho_ui_core::{
    ExtensionSetting, ExtensionSettingValue as Value, ExtensionsSetSettingParams as Setting,
};

fn fact(label: &'static str, text: String) -> SettingItem {
    SettingItem::new(label, super::super::value(text, super::super::Tone::Muted))
}

pub(super) fn sections(entry: &ExtensionEntry, target: &Target) -> Vec<Section> {
    let mut groups = Vec::new();
    if let Some(settings) = &entry.settings {
        let mut section = Section::named("Settings");
        if let Some(error) = &settings.error {
            section = section.item(problem(
                format!("Couldn't read settings file: {error}").into(),
                "extension-settings-error",
            ));
        } else {
            let editor = Editor {
                target: target.clone(),
                revision: settings.revision.clone(),
                id: entry.id.clone(),
            };
            for field in &settings.fields {
                section = section.item(editor.field(field, &entry.status));
            }
        }
        if !settings.unused.is_empty() {
            section = section.item(message(
                format!("Unused settings (kept): {}", settings.unused.join(", ")).into(),
            ));
        }
        groups.push(section);
    }
    let mut facts = Section::named("What it may do");
    if let Some(d) = &entry.definition {
        if !d.git_hosts.is_empty() {
            facts = facts.item(fact(CONNECTS, permissions(&d.git_hosts)));
        }
        facts = facts.items([
            fact("Runs", permissions(&d.runs)),
            fact("Writes to", permissions(&d.writes)),
        ]);
        if d.guard {
            facts = facts.item(fact(CHECKS, CHECKS_VALUE.into()));
        }
    }
    groups.push(facts);
    let mut facts = Section::named("About");
    if let Some(d) = &entry.definition {
        facts = facts.item(fact("Version", d.version.clone()));
    }
    facts = facts.item(fact("Name in commands", entry.id.clone()));
    for (name, path) in [
        (FILE, entry.path.as_ref()),
        ("Settings file", entry.settings.as_ref().map(|s| &s.path)),
    ] {
        if let Some(path) = path.cloned() {
            facts = facts.item(SettingItem::render(move |_, _, _| {
                v_flex()
                    .w_full()
                    .gap(space::PART)
                    .text_sm()
                    .child(name)
                    .child(path_row(name, &path))
            }));
        }
    }
    if !entry.pending.is_empty() {
        facts = facts.item(nothing("Not yet supported").description(entry.pending.join(", ")));
    }
    groups.push(facts);
    groups
}

struct Text {
    input: gpui_kit::Entity<TextareaState>,
    waits: Waits,
}

#[derive(Clone)]
struct Editor {
    target: Target,
    revision: String,
    id: String,
}

impl Editor {
    fn save(&self, key: &str, value: Option<Value>, cx: &mut App) {
        let params = Setting::new(
            self.target.spot.workspace.clone(),
            self.id.clone(),
            self.revision.clone(),
            key.to_owned(),
            value,
        );
        self.target.send(ExtensionWrite::Setting(params), cx);
    }

    fn field(&self, field: &ExtensionSetting, status: &Status) -> SettingItem {
        let mut title = field.name.replace('_', " ");
        if let Some(first) = title.get_mut(..1) {
            first.make_ascii_uppercase();
        }
        let title = SharedString::from(title);
        let key = field.name.clone();
        let id = SharedString::from(format!("extension-{}-{key}", self.id));
        let editor = self.clone();
        let value = field.value.as_ref().unwrap_or(&field.default);
        let read_only = || nothing(title.clone()).description("Read only");
        if !matches!(status, Status::Enabled | Status::Disabled) && !super::needs_review(status) {
            return read_only();
        }
        let label = title.clone();
        let invalid = field.error.is_some();
        let control: Control = match (&field.default, value) {
            (Value::Bool(_), Value::Bool(_)) if invalid => {
                let items = ["On", "Off"].map(|name| choices::Choice {
                    value: name.into(),
                    label: name.into(),
                });
                Box::new(choices::control(
                    id,
                    label,
                    &self.key(),
                    items.into(),
                    None,
                    "Not set",
                    move |v, _, cx| editor.save(&key, Some(Value::Bool(v == "On")), cx),
                ))
            }
            (Value::Bool(_), Value::Bool(on)) => {
                let on = *on;
                Box::new(move |_, _, _| {
                    let (editor, key) = (editor.clone(), key.clone());
                    Switch::new(id.clone())
                        .accessibility_label(label.clone())
                        .with_size(FIELD)
                        .checked(on)
                        .disabled(editor.target.busy)
                        .on_click(move |on, _, cx| editor.save(&key, Some(Value::Bool(*on)), cx))
                        .into_any_element()
                })
            }
            (Value::String(_), Value::String(text)) if !field.choices.is_empty() => {
                let items = field
                    .choices
                    .iter()
                    .map(|v| choices::Choice {
                        value: v.clone().into(),
                        label: v.clone().into(),
                    })
                    .collect();
                Box::new(choices::control(
                    id,
                    label,
                    &self.key(),
                    items,
                    (!invalid).then(|| (text.clone().into(), choices::Layout::Search)),
                    "Not set",
                    move |v, _, cx| editor.save(&key, Some(Value::String(v.to_string())), cx),
                ))
            }
            (Value::Int(_), Value::Int(n)) => self.integer(
                id,
                label,
                key,
                if invalid {
                    String::new()
                } else {
                    n.to_string()
                },
            ),
            (Value::String(_), Value::String(text)) => self.text(
                id,
                label,
                key,
                if invalid { String::new() } else { text.clone() },
            ),
            _ => return read_only(),
        };
        self.with_reset(title, field, control)
    }

    fn with_reset(
        &self,
        title: SharedString,
        field: &ExtensionSetting,
        control: Control,
    ) -> SettingItem {
        let editor = self.clone();
        let key = field.name.clone();
        let reset = field.value.is_some() || field.error.is_some();
        let error = field.error.clone();
        let control = SettingField::<SharedString>::render(move |options, window, cx| {
            let button = reset.then(|| {
                let (editor, key) = (editor.clone(), key.clone());
                Button::new(format!("extension-reset-{}-{key}", editor.id))
                    .with_size(TOOL)
                    .label("Reset")
                    .disabled(editor.target.busy)
                    .on_click(move |_, _, cx| editor.save(&key, None, cx))
            });
            v_flex()
                .w_full()
                .max_w_full()
                .items_end()
                .gap(space::PART)
                .child(control(options, window, cx))
                .children(error.as_ref().map(|why| {
                    div()
                        .text_sm()
                        .text_color(cx.theme().danger)
                        .child(why.clone())
                }))
                .children(button)
        });
        super::super::described(
            SettingItem::new(title, control).disabled(self.target.busy),
            (!field.description.is_empty()).then(|| field.description.clone()),
        )
    }

    // Select and Input retain their callbacks. A new read can mean a new machine
    // even when both copies of the script have identical settings revisions.
    fn key(&self) -> String {
        format!("{}-{}", self.target.read, self.revision)
    }

    fn integer(
        &self,
        id: SharedString,
        label: SharedString,
        key: String,
        initial: String,
    ) -> Control {
        let editor = self.clone();
        Box::new(move |_, window, cx| {
            let editor = editor.clone();
            let state = window.use_keyed_state(
                SharedString::from(format!("{id}-{}", editor.key())),
                cx,
                |window, cx| {
                    let input =
                        cx.new(|cx| InputState::new(window, cx).default_value(initial.clone()));
                    let (editor, key, initial) = (editor.clone(), key.clone(), initial.clone());
                    cx.subscribe(&input, move |_, input, event: &InputEvent, cx| {
                        let text = input.read(cx).value();
                        if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur)
                            && text.as_ref() != initial
                        {
                            let Ok(n) = text.parse() else { return };
                            editor.save(&key, Some(Value::Int(n)), cx);
                        }
                        cx.notify();
                    })
                    .detach();
                    input
                },
            );
            let input = state.read(cx).clone();
            let invalid = input.read(cx).value().parse::<i64>().is_err();
            v_flex()
                .w(rems(CONTROL_REMS))
                .max_w_full()
                .child(
                    Input::new(&input)
                        .id(id.clone())
                        .aria_label(label.clone())
                        .with_size(FIELD)
                        .disabled(editor.target.busy),
                )
                .children(invalid.then(|| {
                    div()
                        .text_color(cx.theme().danger)
                        .child("Enter a whole number.")
                }))
                .into_any_element()
        })
    }

    fn text(&self, id: SharedString, label: SharedString, key: String, initial: String) -> Control {
        let editor = self.clone();
        Box::new(move |_, window, cx| {
            let state = window.use_keyed_state(
                SharedString::from(format!("{id}-{}", editor.key())),
                cx,
                |window, cx| {
                    let input =
                        cx.new(|cx| TextareaState::new(window, cx).default_value(initial.clone()));
                    let saved = initial.clone();
                    let waits = waits_while(cx, move |text: &Text, cx| {
                        text.input.read(cx).value().as_ref() != saved
                    });
                    let (editor, key, initial) = (editor.clone(), key.clone(), initial.clone());
                    cx.subscribe(&input, move |_, input, event: &InputEvent, cx| {
                        if matches!(event, InputEvent::Blur) {
                            let value = input.read(cx).value();
                            if value.as_ref() != initial {
                                editor.save(&key, Some(Value::String(value.to_string())), cx);
                            }
                        }
                    })
                    .detach();
                    Text { input, waits }
                },
            );
            let text = state.read(cx);
            div()
                .w(rems(CONTROL_REMS))
                .max_w_full()
                .child(
                    textarea(&text.input, OnRestart::Waits(&text.waits))
                        .accessibility_id(id.clone())
                        .aria_label(label.clone())
                        .disabled(editor.target.busy),
                )
                .into_any_element()
        })
    }
}
