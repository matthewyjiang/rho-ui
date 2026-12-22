//! The rows and sections the Machines page's inspector is built from, laid
//! out as Kit lays out a settings page's items and groups. Kit draws a
//! `SettingItem` only among a `SettingPage`'s groups, one under another,
//! and the inspector sits beside the page's view of the machines.

use gpui_kit::component::{
    group_box::{GroupBox, GroupBoxVariants as _},
    h_flex,
    label::Label,
    v_flex, ActiveTheme as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, AnyElement, App, IntoElement, ParentElement as _, RenderOnce, SharedString, Styled as _,
    Window,
};

use crate::window_fit::Room;

/// One row: its title, with any description under it, on the leading side,
/// and its control on the trailing side, or under them once
/// [`Self::vertical`] and in a narrow window. Kit's `SettingItem`, outside a settings page.
#[derive(IntoElement)]
pub(super) struct Row {
    title: SharedString,
    description: Option<SharedString>,
    control: AnyElement,
    vertical: bool,
    disabled: bool,
}

impl Row {
    pub(super) fn new(title: impl Into<SharedString>, control: impl IntoElement) -> Self {
        Self {
            title: title.into(),
            description: None,
            control: control.into_any_element(),
            vertical: false,
            disabled: false,
        }
    }

    /// Says `description` under the title, if there is one.
    pub(super) fn description(mut self, description: Option<impl Into<SharedString>>) -> Self {
        self.description = description.map(Into::into);
        self
    }

    /// Puts the control under the title, for one too wide to sit beside it.
    pub(super) fn vertical(mut self) -> Self {
        self.vertical = true;
        self
    }

    /// Dims the row, as Kit dims a disabled item; its control disables
    /// itself.
    pub(super) fn disabled(mut self) -> Self {
        self.disabled = true;
        self
    }
}

impl RenderOnce for Row {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let vertical = self.vertical || Room::of(window) == Room::Page;
        let text = v_flex()
            .map(|this| {
                if vertical {
                    this.w_full()
                } else {
                    // The inspector is narrower than a settings page: the
                    // title wraps before the control gives way.
                    this.flex_1().min_w_0().max_w_3_5()
                }
            })
            .child(Label::new(self.title).text_sm())
            .when_some(self.description, |this, description| {
                this.child(div().text_sm().text_color(muted).child(description))
            });
        let row = if vertical {
            v_flex()
        } else {
            h_flex().justify_between()
        };
        row.w_full()
            .gap_3()
            .when(self.disabled, |this| this.opacity(0.5))
            .child(text)
            .child(
                div()
                    .when(!vertical, gpui_kit::Styled::flex_shrink_0)
                    .child(self.control),
            )
    }
}

/// A section of rows: a filled Kit group box, as a settings page's groups
/// are, with `title` above it if there is one.
pub(super) fn section(
    id: impl Into<SharedString>,
    title: Option<SharedString>,
    rows: impl IntoIterator<Item = AnyElement>,
) -> GroupBox {
    GroupBox::new()
        .id(id.into())
        .fill()
        .when_some(title, GroupBox::title)
        .children(rows)
}
