//! Short choices use the same radio group as Appearance. Longer lists and
//! Add provider share a searchable Select whose lifetime follows its row.

use gpui_kit::component::{
    select::{SearchableVec, Select, SelectEvent, SelectItem, SelectState},
    setting::{RenderOptions, SettingField},
    AxisExt as _, IndexPath, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    rems, AnyElement, App, AppContext as _, ClickEvent, Entity, IntoElement as _, SharedString,
    Styled as _, Subscription, Window,
};

use super::super::{
    narrow::{menu_width, row_width},
    CONTROL_REMS,
};
use crate::segmented;

#[derive(Clone, PartialEq)]
pub(in crate::settings_view) struct Choice {
    pub(in crate::settings_view) value: SharedString,
    pub(in crate::settings_view) label: SharedString,
}

impl SelectItem for Choice {
    type Value = SharedString;

    fn title(&self) -> SharedString {
        self.label.clone()
    }

    fn value(&self) -> &SharedString {
        &self.value
    }

    fn matches(&self, query: &str) -> bool {
        let query = query.to_lowercase();
        self.label.to_lowercase().contains(&query) || self.value.to_lowercase().contains(&query)
    }
}

struct Picker {
    items: Vec<Choice>,
    state: Entity<SelectState<SearchableVec<Choice>>>,
    _subscription: Subscription,
}

/// The width of an open picker. Choices a little wider than the trailing
/// column can use a line under the label instead of requiring a menu.
const PICKER_REMS: f32 = 20.;

#[derive(Clone, Copy, PartialEq)]
pub(in crate::settings_view) enum Layout {
    Inline,
    Stacked,
    Search,
}

pub(in crate::settings_view) fn layout(items: &[Choice], window: &Window, cx: &App) -> Layout {
    let room = rems(PICKER_REMS).to_pixels(window.rem_size());
    if items.len() < 2 || items.iter().fold(0., |min, _| min + segmented::SQUARE.0) > PICKER_REMS {
        return Layout::Search;
    }
    let width = segmented::required_width(items.iter().map(|item| item.label.clone()), window, cx);
    if row_width(window, cx).is_some_and(|row| width > row) {
        Layout::Search
    } else if width <= rems(CONTROL_REMS).to_pixels(window.rem_size()) {
        Layout::Inline
    } else if width <= room {
        Layout::Stacked
    } else {
        Layout::Search
    }
}

/// [`control`] as a whole field.
pub(in crate::settings_view) fn field(
    id: SharedString,
    label: SharedString,
    machine: &crate::machines::MachineId,
    items: Vec<Choice>,
    selection: Option<(SharedString, Layout)>,
    pick: impl Fn(&SharedString, &mut Window, &mut App) + Clone + 'static,
) -> SettingField<SharedString> {
    let look = Look::default();
    SettingField::render(control(id, label, machine, items, selection, look, pick))
}

/// How a [`control`] looks where it isn't a page's usual one.
#[derive(Clone, Copy)]
pub(super) struct Look {
    /// Its width, in rems.
    pub(super) width: Option<f32>,
    /// What it says with nothing chosen.
    pub(super) unset: &'static str,
}

impl Default for Look {
    fn default() -> Self {
        Self {
            width: None,
            unset: "Not set",
        }
    }
}

/// `None` for an action picker (Add provider) that never keeps a selection.
/// `of` is whose value it picks, which its state goes with.
pub(super) fn control(
    id: SharedString,
    label: SharedString,
    of: &impl std::fmt::Display,
    items: Vec<Choice>,
    selection: Option<(SharedString, Layout)>,
    look: Look,
    pick: impl Fn(&SharedString, &mut Window, &mut App) + Clone + 'static,
) -> impl Fn(&RenderOptions, &mut Window, &mut App) -> AnyElement {
    let key = SharedString::from(format!("{id}-picker-{of}"));
    move |options, window, cx| {
        let width = rems(match look.width {
            Some(width) => width,
            None if options.layout().is_vertical() => PICKER_REMS,
            None => CONTROL_REMS,
        });
        if let Some((current, Layout::Inline | Layout::Stacked)) = &selection {
            return segmented::group(
                id.clone(),
                label.clone(),
                items.iter().map(|item| {
                    let value = item.value.clone();
                    let pick = pick.clone();
                    segmented::item(
                        format!("{id}-{value}"),
                        item.label.clone(),
                        (&item.value, current),
                        Some(move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                            pick(&value, window, cx);
                        }),
                        window,
                        cx,
                    )
                    .flex_grow(1.)
                }),
            )
            .w(width)
            .when(options.layout().is_vertical(), gpui_kit::Styled::w_full)
            .into_any_element();
        }
        let current = selection.as_ref().map(|(value, _)| value);
        let selected = items.iter().position(|item| Some(&item.value) == current);
        let new_picker = |window: &mut Window, cx: &mut gpui_kit::Context<'_, Picker>| {
            let listed = SearchableVec::new(items.clone());
            let index = selected.map(|row| IndexPath::default().row(row));
            let state = cx.new(|cx| SelectState::new(listed, index, window, cx).searchable(true));
            let pick = pick.clone();
            let subscription = cx.subscribe_in(
                &state,
                window,
                move |_, _, event: &SelectEvent<SearchableVec<Choice>>, window, cx| {
                    if let SelectEvent::Confirm(Some(value)) = event {
                        pick(value, window, cx);
                    }
                },
            );
            Picker {
                items: items.clone(),
                state,
                _subscription: subscription,
            }
        };
        let picker = window.use_keyed_state(key.clone(), cx, new_picker);
        // Kit keeps the previous query over a replaced, unfiltered list.
        // A changed list needs a fresh search as well as new rows.
        if picker.read(cx).items != items {
            picker.update(cx, |picker, cx| *picker = new_picker(window, cx));
        }
        let state = picker.read(cx).state.clone();
        let wanted = selected.map(|index| &items[index].value);
        if state.read(cx).selected_value() != wanted {
            state.update(cx, |state, cx| match wanted {
                Some(value) => state.set_selected_value(value, window, cx),
                None => state.set_selected_index(None, window, cx),
            });
        }
        Select::new(&state)
            .id(id.clone())
            .accessibility_label(label.clone())
            .placeholder(if current.is_none() {
                label.clone()
            } else {
                look.unset.into()
            })
            .with_size(options.size())
            .w(width)
            .max_w_full()
            .menu_width(menu_width(PICKER_REMS, window))
            .into_any_element()
    }
}
