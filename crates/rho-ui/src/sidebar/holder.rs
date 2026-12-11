//! The row of an outside agent of a machine's, such as an MCP client of
//! its `rho mcp serve`, over the sessions it started on linked machines
//! (rho 3.18): "grok via MCP", named by the MCP server token it called
//! with, on one line, with its machine's tag when there is more than one
//! machine. A click toggles its fold. Hover and right-click offer moves
//! of the sessions under it, never of the token itself.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    h_flex, menu::ContextMenuExt as _, ActiveTheme as _, Icon, Sizable as _, StyledExt as _,
};
use gpui_kit::{
    div, rems, AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _,
};

use super::{move_menu, MenuRow, SidebarView, GUTTER_REMS, MACHINE_LABEL_REMS, SHELVED_ROW_REMS};
use crate::machines::MachineTag;
use crate::session_list::{shelf::Shelf, Row};

/// A holder's row: one line, as tall as a shelved row.
pub(super) const HOLDER_ROW_REMS: f32 = SHELVED_ROW_REMS;

impl SidebarView {
    /// Holder `row`'s line, with `machine`, its machine's tag.
    pub(super) fn render_holder(
        &self,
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
        let actions = if self.row_state(row).hovered {
            match row.shelf {
                Shelf::Active => self.render_actions(row, cx),
                Shelf::Snoozed | Shelf::Settled => Self::icon_actions(row, cx),
            }
        } else {
            None
        };
        let right = actions.or_else(|| {
            machine.map(|tag| {
                let id = SharedString::from(format!("{}-machine", row.element_id));
                tag.element(id, Some(rems(MACHINE_LABEL_REMS)), theme)
                    .into_any_element()
            })
        });
        let view = cx.weak_entity();
        let hover_key = row.id.clone();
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
            .on_hover(move |hovered, _, cx| {
                let _ = view.update(cx, |this, cx| {
                    if *hovered {
                        this.hover(&hover_key, cx);
                    } else {
                        this.unhover(&hover_key, cx);
                    }
                });
            })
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
            .children(right);
        let menu = MenuRow::new(row);
        let line = if menu.offered.is_empty() {
            line.into_any_element()
        } else {
            let view = cx.weak_entity();
            line.context_menu(move |popup, window, cx| move_menu(popup, &view, &menu, window, cx))
                .into_any_element()
        };
        div()
            .h(rems(HOLDER_ROW_REMS))
            .px_2()
            .py(rems(GUTTER_REMS))
            .child(line)
            .into_any_element()
    }
}
