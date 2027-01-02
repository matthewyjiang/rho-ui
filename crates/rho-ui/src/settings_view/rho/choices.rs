//! Short choices use the same radio group as Appearance. Longer lists and
//! Add provider share a searchable Select whose lifetime follows its row.

use gpui_kit::component::{
    select::{SearchableVec, Select, SelectDelegate, SelectEvent, SelectItem, SelectState},
    setting::{RenderOptions, SettingField},
    ActiveTheme as _, AxisExt as _, IndexPath, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, rems, AnyElement, App, AppContext as _, ClickEvent, Div, Entity, IntoElement,
    ParentElement as _, Rems, SharedString, Styled as _, Subscription, Task, Window,
};

use super::super::{narrow::row_width, CONTROL_REMS};
use crate::segmented;

#[derive(Clone, PartialEq)]
pub(in crate::settings_view) struct Choice {
    pub(in crate::settings_view) value: SharedString,
    pub(in crate::settings_view) label: SharedString,
    place: Place,
}

/// Where a picker lists a choice.
#[derive(Clone, Copy, PartialEq)]
enum Place {
    Listed,
    /// Under a line, after all that are [`Self::Listed`].
    Last,
}

impl Choice {
    pub(in crate::settings_view) fn new(
        value: impl Into<SharedString>,
        label: impl Into<SharedString>,
    ) -> Self {
        Self {
            value: value.into(),
            label: label.into(),
            place: Place::Listed,
        }
    }

    /// Set apart under a line, after a picker's other choices.
    pub(in crate::settings_view) fn last(self) -> Self {
        Self {
            place: Place::Last,
            ..self
        }
    }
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

/// A picker's choices: one section for each [`Place`].
struct Sections([SearchableVec<Choice>; 2]);

impl Sections {
    fn new(items: &[Choice]) -> Self {
        Self([Place::Listed, Place::Last].map(|place| {
            let placed = items.iter().filter(|item| item.place == place);
            SearchableVec::new(placed.cloned().collect::<Vec<_>>())
        }))
    }
}

impl SelectDelegate for Sections {
    type Item = Choice;

    fn sections_count(&self, _: &App) -> usize {
        self.0.len()
    }

    fn items_count(&self, section: usize) -> usize {
        self.0[section].items_count(0)
    }

    fn item(&self, at: IndexPath) -> Option<&Choice> {
        self.0[at.section].item(IndexPath::default().row(at.row))
    }

    fn position<V>(&self, value: &V) -> Option<IndexPath>
    where
        Choice: SelectItem<Value = V>,
        V: PartialEq,
    {
        let mut sections = self.0.iter().enumerate();
        sections.find_map(|(section, items)| Some(items.position(value)?.section(section)))
    }

    fn perform_search(&mut self, query: &str, window: &mut Window, cx: &mut App) -> Task<()> {
        for items in &mut self.0 {
            // A `SearchableVec` has searched once this returns.
            items.perform_search(query, window, cx).detach();
        }
        Task::ready(())
    }

    /// The line above the last choices. Kit gives each header the height of
    /// the first section's, which has none, so the line takes no room.
    fn render_section_header(
        &self,
        section: usize,
        _: &mut Window,
        cx: &mut App,
    ) -> Option<AnyElement> {
        let first = self.0.iter().position(|items| items.items_count(0) > 0)?;
        (section > first).then(|| {
            let line = div().absolute().bottom_0().w_full().border_t_1();
            let line = line.border_color(cx.theme().border);
            div().relative().child(line).into_any_element()
        })
    }
}

struct Picker {
    items: Vec<Choice>,
    state: Entity<SelectState<Sections>>,
    _subscription: Subscription,
}

/// The widest picker. Choices a little wider than the trailing column can
/// use a line under the label instead of requiring a menu.
pub(in crate::settings_view) const PICKER_REMS: f32 = 20.;
/// What a menu's row has beside its label: Kit's insets, and room for the
/// check and the scrollbar.
const ROW_REMS: f32 = 3.;

/// `select` at `width`, and its menu with it: Kit opens one as wide as the
/// box around its field.
pub(in crate::settings_view) fn sized<D>(select: Select<D>, width: Rems) -> Div
where
    D: SelectDelegate + 'static,
    Select<D>: IntoElement,
{
    div().w(width).max_w_full().child(select.w_full())
}

/// How wide a picker of `items` is beside its label, and so its menu: as the
/// other controls, or wider for a longer label.
fn picker_width(items: &[Choice], window: &Window, cx: &App) -> Rems {
    let widest = items.iter().fold(0., |widest: f32, item| {
        let label = segmented::required_width([item.label.clone()], window, cx);
        widest.max(label / window.rem_size())
    });
    rems((widest + ROW_REMS).clamp(CONTROL_REMS, PICKER_REMS))
}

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
    SettingField::render(control(
        id, label, machine, items, selection, "Not set", pick,
    ))
}

/// `None` for an action picker (Add provider) that never keeps a selection.
/// `of` is whose value it picks, which its state goes with.
pub(in crate::settings_view) fn control(
    id: SharedString,
    label: SharedString,
    of: &impl std::fmt::Display,
    items: Vec<Choice>,
    selection: Option<(SharedString, Layout)>,
    unset: &'static str,
    pick: impl Fn(&SharedString, &mut Window, &mut App) + Clone + 'static,
) -> impl Fn(&RenderOptions, &mut Window, &mut App) -> AnyElement {
    let key = SharedString::from(format!("{id}-picker-{of}"));
    move |options, window, cx| {
        let vertical = options.layout().is_vertical();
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
            .w(rems(CONTROL_REMS))
            .when(vertical, gpui_kit::Styled::w_full)
            .into_any_element();
        }
        let current = selection.as_ref().map(|(value, _)| value);
        let selected = items.iter().position(|item| Some(&item.value) == current);
        let new_picker = |window: &mut Window, cx: &mut gpui_kit::Context<'_, Picker>| {
            let listed = Sections::new(&items);
            let index = current.and_then(|value| listed.position(value));
            let state = cx.new(|cx| SelectState::new(listed, index, window, cx).searchable(true));
            let pick = pick.clone();
            let subscription = cx.subscribe_in(
                &state,
                window,
                move |_, _, event: &SelectEvent<Sections>, window, cx| {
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
        let select = Select::new(&state)
            .id(id.clone())
            .accessibility_label(label.clone())
            .placeholder(if current.is_none() {
                label.clone()
            } else {
                unset.into()
            })
            .disabled(options.is_disabled())
            .with_size(options.size());
        let width = if vertical {
            rems(PICKER_REMS)
        } else {
            picker_width(&items, window, cx)
        };
        sized(select, width).into_any_element()
    }
}
