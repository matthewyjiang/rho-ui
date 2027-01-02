//! One row of the Updates dialog, drawn.

use gpui_kit::component::{
    button::Button, h_flex, spinner::Spinner, v_flex, ActiveTheme as _, Icon, Sizable as _,
};
use gpui_kit::{
    assets::IconName as Lucide, div, prelude::FluentBuilder as _, AnyElement, App, Div, Hsla,
    InteractiveElement as _, IntoElement as _, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _,
};

use super::{
    super::{Item, Row, Updates},
    key,
};
use crate::design;

/// One row, drawn.
pub(super) struct Line {
    pub(super) row: Row,
    /// Room for a checkbox, which holds one if the user may leave it out.
    pub(super) checkbox: Option<Div>,
    pub(super) left_out: bool,
    pub(super) icon: Option<Lucide>,
    /// Why it can't go, under its versions.
    pub(super) why: Option<String>,
    pub(super) said: Said,
    /// What to do about it, at the right.
    pub(super) button: Option<Button>,
    pub(super) needs: Option<AnyElement>,
}

/// A row's state at its right: an icon and a word or two, in a color.
#[derive(Default)]
pub(super) struct Said {
    pub(super) icon: Option<Lucide>,
    pub(super) spinning: bool,
    pub(super) text: SharedString,
    pub(super) color: Hsla,
}

impl Line {
    /// One row: its checkbox while choosing, its icon, its name over its
    /// versions, its state at the right, and under it, what it needs. The
    /// rows after the first, `at` 0, have a line above them.
    pub(super) fn render(self, at: usize, updates: &Updates, cx: &App) -> AnyElement {
        let (row, said) = (self.row, self.said);
        let theme = cx.theme();
        let id = key(&row.item);
        let name = h_flex()
            .gap(design::space::PART)
            .text_sm()
            .child(updates.name(&row.item, cx))
            .when(row.item == Item::App, |name| {
                name.child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child("this app"),
                )
            });
        let versions = h_flex()
            .gap_1()
            .text_xs()
            .text_color(theme.muted_foreground)
            .children(row.from.clone())
            .when_some(row.to, |versions, to| {
                versions
                    .child("→")
                    .child(div().text_color(theme.foreground).child(to))
            });
        let why = self.why.map(|why| {
            div()
                .id(SharedString::from(format!("update-why-{id}")))
                .test_support()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(why)
        });
        let state = h_flex()
            .id(SharedString::from(format!("update-state-{id}")))
            .test_support()
            .aria_label(said.text.clone())
            .gap_1()
            .flex_shrink_0()
            .text_xs()
            .text_color(said.color)
            .children(said.icon.map(|icon| {
                if said.spinning {
                    Spinner::new().icon(icon).xsmall().into_any_element()
                } else {
                    Icon::new(icon).xsmall().into_any_element()
                }
            }))
            .child(said.text);
        v_flex()
            .id(SharedString::from(format!("update-row-{id}")))
            .test_support()
            .px_3()
            .py_2p5()
            .gap_2()
            .when(at > 0, |row| row.border_t_1().border_color(theme.border))
            .child(
                h_flex()
                    .gap_3()
                    .when(self.left_out, |line| line.opacity(0.6))
                    .children(self.checkbox)
                    .children(self.icon.map(|icon| {
                        Icon::new(icon)
                            .small()
                            .flex_shrink_0()
                            .text_color(theme.muted_foreground)
                    }))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(name)
                            .child(versions)
                            .children(why),
                    )
                    .child(state)
                    .children(self.button),
            )
            .children(self.needs)
            .into_any_element()
    }
}
