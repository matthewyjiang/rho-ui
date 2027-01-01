use super::super::{
    nothing,
    rho::{choices, Control},
    CONTROL_REMS,
};
use super::{
    control, message, path_row, review::permissions, ExtensionEntry, ExtensionWrite, Section,
    Status, Target,
};
use crate::design::{space, FIELD, TOOL};
use gpui_kit::component::{
    button::Button,
    h_flex,
    input::{Input, InputEvent, InputState},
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

pub(super) fn sections(entry: &ExtensionEntry, target: &Target) -> Vec<Section> {
    let mut groups = Vec::new();
    let description = entry
        .definition
        .as_ref()
        .map(|d| d.description.clone())
        .unwrap_or_default();
    let (shown, action) = (entry.clone(), target.clone());
    groups.push(Section::new().item(SettingItem::render(move |_, _, cx| {
        h_flex()
            .w_full()
            .gap(space::SIBLING)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(description.clone()),
            )
            .child(control(&shown, &action, cx))
    })));
    if let Some(settings) = &entry.settings {
        let mut section = Section::named("Settings");
        if let Some(error) = &settings.error {
            section = section.item(message(
                format!("Couldn't read settings file: {error}").into(),
                true,
            ));
        } else {
            let editor = Editor {
                target: target.clone(),
                revision: settings.revision.clone(),
                id: entry.id.clone(),
            };
            for field in &settings.fields {
                section = section.item(editor.field(
                    field,
                    matches!(entry.status, Status::Enabled | Status::Disabled),
                ));
            }
        }
        if !settings.unused.is_empty() {
            section = section.item(message(
                format!("Unused settings (kept): {}", settings.unused.join(", ")).into(),
                false,
            ));
        }
        groups.push(section);
    }
    let mut facts = Section::named("What it may do");
    if let Some(d) = &entry.definition {
        facts = facts.items([
            nothing("Runs").description(permissions(&d.runs)),
            nothing("Writes to").description(permissions(&d.writes)),
            nothing("Version").description(d.version.clone()),
        ]);
    }
    for (name, path) in [
        ("File", entry.path.as_ref()),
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

    fn field(&self, field: &ExtensionSetting, editable: bool) -> SettingItem {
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
        if !editable {
            return read_only();
        }
        let label = title.clone();
        let control: Control = match (&field.default, value) {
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
                    Some((text.clone().into(), choices::Layout::Search)),
                    "Not set",
                    move |v, _, cx| editor.save(&key, Some(Value::String(v.to_string())), cx),
                ))
            }
            (Value::Int(_), Value::Int(n)) => self.input(id, label, key, n.to_string(), true),
            (Value::String(_), Value::String(text)) => {
                self.input(id, label, key, text.clone(), false)
            }
            _ => return read_only(),
        };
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

    fn input(
        &self,
        id: SharedString,
        label: SharedString,
        key: String,
        initial: String,
        integer: bool,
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
                            let value = if integer {
                                let Ok(n) = text.parse() else { return };
                                Value::Int(n)
                            } else {
                                Value::String(text.to_string())
                            };
                            editor.save(&key, Some(value), cx);
                        }
                        cx.notify();
                    })
                    .detach();
                    input
                },
            );
            let input = state.read(cx).clone();
            let invalid = integer && input.read(cx).value().parse::<i64>().is_err();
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
}
