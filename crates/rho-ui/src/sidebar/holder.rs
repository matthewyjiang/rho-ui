//! The row of an outside agent of a machine's, such as an MCP client of
//! its `rho mcp serve`, over the sessions it started on linked machines
//! (rho 3.18): "grok via MCP", named by the MCP server token it called
//! with, on one line, with its machine's tag when there is more than one
//! machine. It is no session, so it opens none and offers no move: a click
//! opens or closes its fold, as the line under it does.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{h_flex, ActiveTheme as _, Icon, Sizable as _, StyledExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, rems, AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _,
};

use super::{SidebarView, GUTTER_REMS, MACHINE_LABEL_REMS, SHELVED_ROW_REMS};
use crate::machines::{self, MachineTag};
use crate::session_list::Row;

/// A holder's row: one line, as tall as a shelved row.
pub(super) const HOLDER_ROW_REMS: f32 = SHELVED_ROW_REMS;

impl SidebarView {
    /// Holder `row`'s line, with `machine`, its machine's tag.
    pub(super) fn render_holder(
        row: &Row,
        machine: Option<MachineTag>,
        cx: &Context<'_, Self>,
    ) -> AnyElement {
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let hover = theme.sidebar_accent.opacity(0.5);
        // A holder's row is titled with its name.
        let name = SharedString::from(row.title());
        let key = row.id.clone();
        let tag = machine.map(|tag| {
            h_flex()
                .flex_shrink_0()
                .gap_1()
                .text_xs()
                .text_color(muted)
                .child(Icon::new(tag.icon).xsmall())
                .child(
                    div()
                        .id(SharedString::from(format!("{}-machine", row.element_id)))
                        .test_support()
                        .aria_label(tag.spoken())
                        .max_w(rems(MACHINE_LABEL_REMS))
                        .truncate()
                        .child(tag.label),
                )
                .when(tag.asleep, |this| this.child(machines::moon(theme)))
        });
        let line = h_flex()
            .id(SharedString::from(&row.element_id))
            .test_support()
            .aria_label(SharedString::from(format!("{name} via MCP")))
            .size_full()
            .px_2()
            .gap_2()
            .rounded(theme.radius)
            .cursor_pointer()
            .hover(move |style| style.bg(hover))
            .on_click(cx.listener(move |this, _, _, cx| this.toggle_fold(&key, cx)))
            .child(Icon::new(Lucide::Plug).xsmall().text_color(muted))
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .text_sm()
                    .child(div().min_w_0().truncate().font_medium().child(name))
                    .child(div().flex_shrink_0().text_color(muted).child("via MCP")),
            )
            .children(tag);
        div()
            .h(rems(HOLDER_ROW_REMS))
            .px_2()
            .py(rems(GUTTER_REMS))
            .child(line)
            .into_any_element()
    }
}
