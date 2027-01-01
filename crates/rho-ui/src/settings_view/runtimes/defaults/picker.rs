//! Runtime values use Kit's trailing selection check. Its automatic menu
//! width follows the field; size the field for the widest choice first.
use super::{Editor, Pick};
use crate::{
    design::{space, text_width, LIST_ROW},
    settings_view::CONTROL_REMS,
    window_fit::popup_room,
};
use gpui_kit::component::{
    h_flex,
    select::{SearchableVec, Select, SelectEvent, SelectItem, SelectState},
    setting::SettingField,
    ActiveTheme as _, AxisExt as _, IndexPath, Sizable as _,
};
use gpui_kit::{
    div, px, rems, AnyElement, App, AppContext as _, Entity, IntoElement, ParentElement as _,
    Pixels, RenderOnce, SharedString, Styled as _, Window,
};

#[derive(Clone, PartialEq, IntoElement)]
pub(super) struct Choice {
    pub(super) pick: Pick,
    label: SharedString,
    detail: Option<SharedString>,
}

impl Choice {
    pub(super) fn new(pick: Pick, label: &str) -> Self {
        Self {
            pick,
            label: label.to_owned().into(),
            detail: None,
        }
    }
    pub(super) fn default_for(pick: Pick, value: Option<&str>) -> Self {
        Self {
            pick,
            label: "Default".into(),
            detail: value
                .filter(|name| !name.is_empty() && *name != "Default")
                .map(|name| format!(" · {name}").into()),
        }
    }
}

impl RenderOnce for Choice {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        h_flex()
            .min_w_0()
            .child(div().truncate().child(self.label))
            .children(self.detail.map(|text| {
                div()
                    .min_w_0()
                    .truncate()
                    .text_color(cx.theme().muted_foreground)
                    .child(text)
            }))
    }
}

impl SelectItem for Choice {
    type Value = Pick;
    fn title(&self) -> SharedString {
        self.detail.as_ref().map_or_else(
            || self.label.clone(),
            |detail| format!("{}{detail}", self.label).into(),
        )
    }
    fn value(&self) -> &Pick {
        &self.pick
    }
    fn display_title(&self) -> Option<AnyElement> {
        Some(self.clone().into_any_element())
    }
    fn render(&self, _: &mut Window, _: &mut App) -> impl IntoElement {
        self.clone()
    }
}

pub(super) fn field(
    editor: &Entity<Editor>,
    id: SharedString,
    label: SharedString,
    items: Vec<Choice>,
    selected: usize,
) -> SettingField<SharedString> {
    let key = SharedString::from(format!("{id}-{}", editor.entity_id()));
    let editor = editor.downgrade();
    SettingField::render(move |options, window, cx| {
        // Select caps a list at 20 rem; reserve one standard list row per choice.
        let rem = window.rem_size();
        let room = popup_room(window).height.min(rem * 20.);
        let search = items
            .iter()
            .fold(Pixels::ZERO, |h, _| h + LIST_ROW.to_pixels(rem))
            > room;
        let editor = editor.clone();
        let picker = window.use_keyed_state(
            SharedString::from(format!("{key}-{search}")),
            cx,
            |window, cx| {
                let state = cx.new(|cx| {
                    SelectState::new(
                        SearchableVec::new(items.clone()),
                        Some(IndexPath::default().row(selected)),
                        window,
                        cx,
                    )
                    .searchable(search)
                });
                cx.subscribe(
                    &state,
                    move |_, _, event: &SelectEvent<SearchableVec<Choice>>, cx| {
                        if let SelectEvent::Confirm(Some(choice)) = event {
                            let _ = editor.update(cx, |editor, cx| editor.pick(choice, cx));
                        }
                    },
                )
                .detach();
                state
            },
        );
        let state = picker.read(cx).clone();
        let value = &items[selected].pick;
        if state.read(cx).selected_value() != Some(value) {
            state.update(cx, |state, cx| state.set_selected_value(value, window, cx));
        }
        // Kit's text_sm, input insets + border, one gap and its xsmall check.
        #[expect(
            clippy::disallowed_methods,
            reason = "Kit Select insets the label by border_1 at every scale"
        )]
        const BORDER: Pixels = px(1.);
        let inset = (options.size().input_px() + BORDER) * 2.
            + space::PART.to_pixels(rem)
            + rems(0.75).to_pixels(rem);
        let min = rem * CONTROL_REMS;
        let width = items.iter().fold(min, |w, item| {
            w.max(text_width(&item.title(), rems(0.875), window) + inset)
        });
        let width = if options.layout().is_vertical() {
            width.max(rem * 20.)
        } else {
            width
        };
        Select::new(&state)
            .id(id.clone())
            .accessibility_label(label.clone())
            .with_size(options.size())
            .w(width)
            .max_w_full()
    })
}
