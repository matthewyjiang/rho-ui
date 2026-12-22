//! What the view says of a session whose external runtime lost its own
//! copy of the conversation (`RunState::NotRestored`): a card with Start
//! fresh for a new session on the same runtime and project, or for a lead,
//! a new one in the same folder with the same projects.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{button::Button, h_flex, v_flex, ActiveTheme as _, Icon, Sizable as _};
use gpui_kit::{
    div, AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement as _,
    ParentElement as _, SharedString, Styled as _,
};
use rho_ui_core::{RunState, Runtime};

use super::{SessionEvent, SessionView};
use crate::design::{space, TOOL};

impl SessionView {
    /// Whether the session's runtime lost its own copy of the
    /// conversation, so it takes no more turns.
    pub(super) fn not_restored(&self) -> Option<&str> {
        match self.session.state() {
            RunState::NotRestored(why) => Some(why),
            _ => None,
        }
    }

    /// The card above the composer once the session's runtime couldn't
    /// restore its conversation, with Start fresh on a runtime rho-ui
    /// knows, which it can open a session on.
    pub(super) fn render_not_restored(&self, cx: &mut Context<'_, Self>) -> Option<AnyElement> {
        let why = self.not_restored()?;
        let runtime = self.session.engine().runtime();
        let fresh = runtime.map(|runtime| {
            Button::new("start-fresh")
                .outline()
                .with_size(TOOL)
                .label("Start fresh")
                .on_click(cx.listener(move |_, _, _, cx| {
                    cx.emit(SessionEvent::StartFresh(runtime));
                }))
        });
        let name = runtime.map_or("Its runtime", Runtime::name);
        let theme = cx.theme();
        let card = v_flex()
            .id("not-restored")
            .test_support()
            .w_full()
            .gap(space::SIBLING)
            .p_3()
            .rounded(theme.radius_lg)
            .border_1()
            .border_color(theme.warning)
            .bg(theme.secondary)
            .child(
                h_flex()
                    .gap(space::SIBLING)
                    .min_w_0()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(
                        Icon::new(Lucide::TriangleAlert)
                            .small()
                            .flex_shrink_0()
                            .text_color(theme.warning),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .child(format!("{name} couldn't restore this conversation")),
                    ),
            )
            .children((!why.is_empty()).then(|| {
                div()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(SharedString::from(why.to_owned()))
            }))
            .child(h_flex().gap(space::SIBLING).children(fresh));
        Some(card.into_any_element())
    }
}
