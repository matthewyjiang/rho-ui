//! Background work that failed and nobody heard of, above the composer: the
//! session settled with the agent yet to be given the result, as for a
//! server that broke down. It goes once the agent has it, or as the person
//! closes it.

use gpui_kit::component::{button::Button, Sizable as _};
use gpui_kit::Context;

use super::{one_line, SessionView};
use crate::{
    background::{failed, Opens},
    design::{Notice, Tone, TOOL},
};

impl SessionView {
    /// The first such work, if there is any. A bot's shows in the right panel
    /// alone, as what it runs does.
    pub(super) fn render_unnoticed(&self, cx: &mut Context<'_, Self>) -> Option<Notice> {
        if self.bot_session().is_some() {
            return None;
        }
        let mut unheard = self.session.unheard_background();
        let work = unheard.find(|work| failed(work) && !self.noticed.contains(work.id()))?;
        let close = Button::new("unnoticed-close").on_click(cx.listener({
            let id = work.id().clone();
            move |this, _, _, cx| {
                this.noticed.push(id.clone());
                cx.notify();
            }
        }));
        let opens = Opens::of(work, self.sources(cx).output).map(|opens| {
            let open = Self::open_handler(cx.entity().downgrade());
            let says = match opens {
                Opens::Output(_) => "Show output",
                Opens::Session { .. } | Opens::Waiting(_) => "Open session",
            };
            Button::new("unnoticed-open")
                .outline()
                .with_size(TOOL)
                .label(says)
                .on_click(move |_, window, cx| open(&opens, window, cx))
        });
        let notice = Notice::new("unnoticed", Tone::Error, one_line(work.title()))
            .title("A background job failed")
            .ways(opens)
            .close(close);
        Some(notice)
    }
}
