//! The form's environment variables, or headers: a row each, with its
//! name, where its value comes from (a value, which goes to the
//! credential store, or a variable of the daemon's environment), and the
//! value or the variable. A value already held, stored or in
//! `config.toml`, shows as such and is kept unless one is typed over it;
//! its row keeps its name, which the value belongs to.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputEvent, InputState},
    menu::{DropdownMenu as _, PopupMenuItem},
    v_flex, ActiveTheme as _, Disableable as _, Icon, Sizable as _,
};
use gpui_kit::{
    div, rems, AnyElement, AppContext as _, Context, Entity, IntoElement as _, ParentElement as _,
    SharedString, Styled as _, Subscription, Window,
};
use rho_ui_core::{DraftSource, DraftValue, McpSave};

use super::{Phase, ServerForm};
use crate::design::space;

/// Where a row's value comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Source {
    /// A value, for the credential store.
    Value,
    /// A variable of the daemon's environment.
    Env,
}

/// What a row's value field holds while nothing is typed in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Held {
    /// Nothing: a value is to be typed.
    Nothing,
    /// A value in the credential store.
    Stored,
    /// A value a session found missing from the store.
    Missing,
    /// A value `config.toml` holds itself.
    InConfig,
}

/// One variable or header.
pub(super) struct Row {
    /// Tells it from the others, for its elements' ids.
    key: usize,
    name: Entity<InputState>,
    from: Source,
    value: Entity<InputState>,
    var: Entity<InputState>,
    held: Held,
    _edits: [Subscription; 3],
}

/// The rows of one list: the command's variables, or the URL's headers.
pub(super) struct Rows {
    pub(super) rows: Vec<Row>,
    next: usize,
}

impl Rows {
    /// The rows of `values`, `missing` naming those a session found no
    /// stored value for; an edit's value with none typed is stored.
    pub(super) fn new(
        values: &[DraftValue],
        missing: &[String],
        save: McpSave,
        window: &mut Window,
        cx: &mut Context<'_, ServerForm>,
    ) -> Self {
        let mut rows = Self {
            rows: Vec::new(),
            next: 0,
        };
        for value in values {
            let (from, typed, held) = match &value.source {
                DraftSource::Secret(Some(typed)) => (Source::Value, typed.as_str(), Held::Nothing),
                DraftSource::Secret(None) if missing.contains(&value.name) => {
                    (Source::Value, "", Held::Missing)
                }
                DraftSource::Secret(None) if save == McpSave::Edit => {
                    (Source::Value, "", Held::Stored)
                }
                DraftSource::Secret(None) => (Source::Value, "", Held::Nothing),
                DraftSource::Kept => (Source::Value, "", Held::InConfig),
                DraftSource::Env(var) => (Source::Env, var.as_str(), Held::Nothing),
            };
            rows.push(&value.name, from, typed, held, window, cx);
        }
        rows
    }

    /// Adds a row, its fields holding `name` and `typed`.
    pub(super) fn push(
        &mut self,
        name: &str,
        from: Source,
        typed: &str,
        held: Held,
        window: &mut Window,
        cx: &mut Context<'_, ServerForm>,
    ) {
        let placeholder = match held {
            Held::Nothing => "Its value",
            Held::Stored => "Stored · type to replace",
            Held::Missing => "Paste the value",
            Held::InConfig => "In config.toml · type to move it",
        };
        let field =
            |text: &str, placeholder: &str, window: &mut Window, cx: &mut Context<'_, _>| {
                let (text, placeholder) = (text.to_owned(), placeholder.to_owned());
                cx.new(|cx| {
                    InputState::new(window, cx)
                        .placeholder(placeholder)
                        .default_value(text)
                })
            };
        let (value_typed, var_typed) = match from {
            Source::Value => (typed, ""),
            Source::Env => ("", typed),
        };
        let name = field(name, "NAME", window, cx);
        let value = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(placeholder)
                .masked(true)
                .default_value(value_typed.to_owned())
        });
        let var = field(var_typed, "VARIABLE", window, cx);
        let edits = [&name, &value, &var].map(|input| {
            cx.subscribe(input, |this: &mut ServerForm, _, event, cx| {
                if let InputEvent::Change = event {
                    this.edited(cx);
                }
            })
        });
        self.rows.push(Row {
            key: self.next,
            name,
            from,
            value,
            var,
            held,
            _edits: edits,
        });
        self.next += 1;
    }

    /// What the rows write, as the draft takes it.
    pub(super) fn values(&self, cx: &gpui_kit::App) -> Vec<DraftValue> {
        self.rows
            .iter()
            .map(|row| {
                let name = row.name.read(cx).value().to_string();
                let source = match row.from {
                    Source::Env => DraftSource::Env(row.var.read(cx).value().to_string()),
                    Source::Value => {
                        let typed = row.value.read(cx).unmask_value().to_string();
                        match (typed.is_empty(), row.held) {
                            (true, Held::InConfig) => DraftSource::Kept,
                            (true, _) => DraftSource::Secret(None),
                            (false, _) => DraftSource::Secret(Some(typed)),
                        }
                    }
                };
                DraftValue { name, source }
            })
            .collect()
    }

    /// The rows' elements, then Add `noun`, all disabled while the form
    /// saves.
    pub(super) fn render(
        &self,
        noun: &'static str,
        phase: &Phase,
        cx: &mut Context<'_, ServerForm>,
    ) -> AnyElement {
        let saving = matches!(phase, Phase::Saving);
        let view = cx.entity().downgrade();
        let rows = self.rows.iter().map(|row| {
            let key = row.key;
            let id = |part: &str| SharedString::from(format!("mcp-value-{part}-{key}"));
            let pick = |from: Source| {
                let view = view.clone();
                move |_: &gpui_kit::ClickEvent, _: &mut Window, cx: &mut gpui_kit::App| {
                    let _ = view.update(cx, |this, cx| this.set_from(key, from, cx));
                }
            };
            let (pick_value, pick_env) = (pick(Source::Value), pick(Source::Env));
            let label = match row.from {
                Source::Value => "Value",
                Source::Env => "From env",
            };
            let field = match row.from {
                Source::Value => Input::new(&row.value).mask_toggle(),
                Source::Env => Input::new(&row.var).prefix("$"),
            };
            let remove = view.clone();
            let warning = (row.held == Held::Missing).then(|| {
                h_flex()
                    .gap(space::PART)
                    .text_xs()
                    .text_color(cx.theme().warning)
                    .child(Icon::new(Lucide::KeyRound).xsmall())
                    .child("The server needs this one, and nothing is stored yet.")
            });
            v_flex()
                .gap(space::PART)
                .child(
                    h_flex()
                        .gap(space::SIBLING)
                        .child(
                            div()
                                .w(rems(8.))
                                // A held value belongs to its name: renaming it
                                // would drop the value, so a held row keeps it.
                                .child(
                                    Input::new(&row.name)
                                        .id(id("name"))
                                        .disabled(saving || row.held != Held::Nothing),
                                ),
                        )
                        .child(
                            Button::new(id("from"))
                                .outline()
                                .label(label)
                                .dropdown_caret(true)
                                .disabled(saving)
                                .dropdown_menu(move |menu, _, _| {
                                    menu.item(
                                        PopupMenuItem::new("Value").on_click(pick_value.clone()),
                                    )
                                    .item(PopupMenuItem::new("From env").on_click(pick_env.clone()))
                                }),
                        )
                        .child(div().flex_1().child(field.id(id("value")).disabled(saving)))
                        .child(
                            Button::new(id("remove"))
                                .ghost()
                                .icon(Lucide::X)
                                .accessibility_label("Remove")
                                .disabled(saving)
                                .on_click(move |_, _, cx| {
                                    let _ =
                                        remove.update(cx, |this, cx| this.remove_value(key, cx));
                                }),
                        ),
                )
                .children(warning)
        });
        let add = view.clone();
        v_flex()
            .gap(space::SIBLING)
            .children(rows)
            .child(
                h_flex().child(
                    Button::new("mcp-value-add")
                        .ghost()
                        .small()
                        .icon(Lucide::Plus)
                        .label(format!("Add {noun}"))
                        .disabled(saving)
                        .on_click(move |_, window, cx| {
                            let _ = add.update(cx, |this, cx| this.add_value(window, cx));
                        }),
                ),
            )
            .into_any_element()
    }

    /// The value field of the first row a session found missing, which
    /// Add key opens the dialog to type in.
    pub(super) fn missing(&self) -> Option<Entity<InputState>> {
        self.rows
            .iter()
            .find(|row| row.held == Held::Missing)
            .map(|row| row.value.clone())
    }

    /// Row `key`, if it's still there.
    pub(super) fn row_mut(&mut self, key: usize) -> Option<&mut Row> {
        self.rows.iter_mut().find(|row| row.key == key)
    }

    pub(super) fn remove(&mut self, key: usize) {
        self.rows.retain(|row| row.key != key);
    }
}

impl Row {
    pub(super) fn set_from(&mut self, from: Source) {
        self.from = from;
    }
}
