//! What the view says of a session whose external runtime lost its own
//! copy of the conversation (`RunState::NotRestored`): a card with Start
//! fresh for a new session on the same runtime and project, or for a lead,
//! a new one in the same folder with the same projects.

use gpui_kit::component::{button::Button, Sizable as _};
use gpui_kit::{AnyElement, Context, IntoElement as _};
use rho_ui_core::{RunState, Runtime};

use super::{SessionEvent, SessionView};
use crate::design::{Notice, Tone, TOOL};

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
        let said = format!("{name} couldn't restore this conversation");
        let id = "not-restored";
        let notice = if why.is_empty() {
            Notice::new(id, Tone::Warning, said)
        } else {
            Notice::new(id, Tone::Warning, why.to_owned()).title(said)
        };
        Some(notice.ways(fresh).into_any_element())
    }
}
