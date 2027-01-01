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
    input::{Input, InputState},
    v_flex, ActiveTheme as _, Disableable as _, Icon, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, rems, AnyElement, AppContext as _, Context, Entity, IntoElement as _, ParentElement as _,
    SharedString, Styled as _, Subscription, Window,
};
use rho_ui_core::{DraftSource, DraftValue, McpEditError, McpSave};

use super::{Sent, ServerForm};
use crate::configured::{Lack, Lacking};
use crate::design::space;
use crate::segmented;
use crate::settings_view::settle::Saves;
use crate::view_focus::guard_secret;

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
    /// A value missing from the store, or maybe.
    Missing(Lack),
    /// A value `config.toml` holds itself.
    InConfig,
}

impl Held {
    fn placeholder(self) -> &'static str {
        match self {
            Self::Nothing => "Its value",
            Self::Stored => "Stored · type to replace",
            Self::Missing(_) => "Paste the value",
            Self::InConfig => "In config.toml · type to move it",
        }
    }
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
    /// The rows of `values`, `missing` naming those with no stored value, or
    /// maybe none; an edit's other value with none typed is stored.
    pub(super) fn new(
        values: &[DraftValue],
        missing: &Lacking,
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
                DraftSource::Secret(None) if missing.contains_key(&value.name) => {
                    (Source::Value, "", Held::Missing(missing[&value.name]))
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
                .placeholder(held.placeholder())
                .masked(true)
                .default_value(value_typed.to_owned())
        });
        guard_secret(&value, window, cx);
        let var = field(var_typed, "VARIABLE", window, cx);
        let edits = [&name, &value, &var].map(|input| {
            cx.subscribe_in(
                input,
                window,
                |this: &mut ServerForm, _, event, window, cx| {
                    this.typed(event, window, cx);
                },
            )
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

    /// Has no row say that a value is stored which a save left the server
    /// `lacking`.
    pub(super) fn lack(
        &mut self,
        lacking: &Lacking,
        window: &mut Window,
        cx: &mut Context<'_, ServerForm>,
    ) {
        for row in self.rows.iter_mut().filter(|row| row.held == Held::Stored) {
            if let Some(lack) = lacking.get(row.name.read(cx).value().trim()) {
                row.hold(Held::Missing(*lack), window, cx);
            }
        }
    }

    /// Keeps what is typed, now that the server runs the other way and holds
    /// none of these.
    pub(super) fn leave(&mut self, window: &mut Window, cx: &mut Context<'_, ServerForm>) {
        for row in &mut self.rows {
            row.hold(Held::Nothing, window, cx);
        }
    }

    /// Keeps what is typed, now that `config.toml` has the values `sent`: a
    /// row of one typed then, or from a variable, holds nothing from before.
    pub(super) fn landed(
        &mut self,
        sent: &[DraftValue],
        window: &mut Window,
        cx: &mut Context<'_, ServerForm>,
    ) {
        for row in &mut self.rows {
            let name = row.name.read(cx).value();
            let wrote = |it: &DraftValue| {
                it.name.trim() == name.trim()
                    && !matches!(it.source, DraftSource::Secret(None) | DraftSource::Kept)
            };
            if sent.iter().any(wrote) {
                row.hold(Held::Nothing, window, cx);
            }
        }
    }

    /// Whether one needs a value and has none, for all the form knows.
    pub(super) fn has_blank(&self, cx: &gpui_kit::App) -> bool {
        self.rows.iter().any(|row| {
            let typed = row.value.read(cx).unmask_value();
            row.from == Source::Value && row.held == Held::Nothing && typed.trim().is_empty()
        })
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
                        // Trimmed, as a pasted one often ends in a space.
                        let typed = row.value.read(cx).unmask_value().trim().to_owned();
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

    /// The rows' elements, then Add `noun`, all disabled while `saves` is
    /// busy.
    pub(super) fn render(
        &self,
        noun: &'static str,
        saves: &Saves<Sent, McpEditError>,
        blocked: &[String],
        cx: &mut Context<'_, ServerForm>,
    ) -> AnyElement {
        let saving = saves.is_busy();
        let view = cx.entity().downgrade();
        let rows = self.rows.iter().map(|row| {
            let key = row.key;
            let id = |part: &str| SharedString::from(format!("mcp-value-{part}-{key}"));
            let pick = view.clone();
            let field = match row.from {
                Source::Value => Input::new(&row.value).mask_toggle(),
                Source::Env => Input::new(&row.var).prefix("$"),
            };
            let remove = view.clone();
            let missing = match row.held {
                Held::Missing(Lack::Gone) => Some("Nothing stored yet"),
                Held::Missing(Lack::Unsure) => Some("May not be stored"),
                Held::Nothing | Held::Stored | Held::InConfig => None,
            };
            let warning = missing.map(|said| {
                h_flex()
                    .gap(space::PART)
                    .text_xs()
                    .text_color(cx.theme().warning)
                    .child(Icon::new(Lucide::KeyRound).xsmall())
                    .child(said)
            });
            v_flex()
                .gap(space::PART)
                .child(
                    h_flex()
                        .flex_wrap()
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
                            segmented::choices(
                                id("from"),
                                "Comes from",
                                [(Source::Value, "Value"), (Source::Env, "From env")],
                                &row.from,
                                move |from, _, cx| {
                                    let _ =
                                        pick.update(cx, |this, cx| this.set_from(key, *from, cx));
                                },
                            )
                            .disabled(saving),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w(rems(8.))
                                .child(field.id(id("value")).disabled(saving)),
                        )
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
                .when(blocked.iter().any(|name| name == row.name.read(cx).value().trim()), |line| {
                    line.child(crate::design::problem_line(id("stored"), "A key is already stored under this name. Enter a value to replace it, or use a different name.".into(), cx))
                })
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

    /// The value field of the first row missing its value, which
    /// Add key opens the dialog to type in.
    pub(super) fn missing(&self) -> Option<Entity<InputState>> {
        self.rows
            .iter()
            .find(|row| matches!(row.held, Held::Missing(_)))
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

    fn hold(&mut self, held: Held, window: &mut Window, cx: &mut Context<'_, ServerForm>) {
        self.held = held;
        self.value.update(cx, |value, cx| {
            value.set_placeholder(held.placeholder(), window, cx);
        });
    }
}
