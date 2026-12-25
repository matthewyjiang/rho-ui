//! The notice right above the composer that the session's project has hooks
//! and they don't run, as nobody chose whether to trust them, with the way
//! to do so.
//! Closed, it stays away from that session.
//!
//! The conversation above it never moves for it: it comes and goes only
//! while nothing is drawn there yet, while what is drawn leaves the room
//! free, or as a message sent scrolls it anyway. Until then
//! it waits, or leaves its room empty.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{button::Button, tooltip::Tooltip, ActiveTheme as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, AnyElement, Context, Entity, Global, InteractiveElement as _, IntoElement as _,
    ParentElement as _, Pixels, Rems, SharedString, StatefulInteractiveElement as _, Styled as _,
    Task, Window,
};
use rho_ui_core::{Entry, SessionHooksReport, SessionId};

use super::SessionView;
use crate::design::{notice_row, space, TOOL};
use crate::machines::place;
use crate::rho_settings::{HookSwitch, RhoSettings};
use crate::settings_view::ask_to_trust_hooks;
use crate::store::StateDb;

/// The notice's height, a small button and its padding, whatever it says:
/// what the conversation has to spare for it.
const HEIGHT: Rems = Rems(3.);

/// How many sessions stay noted as closed. Each is one a person closed by
/// hand, at about 100 bytes with its index, so a page's copy of the database
/// grows by 50 KB at most.
const CLOSED_MOST: usize = 500;

/// The sessions whose notice was closed, the last [`CLOSED_MOST`].
pub(crate) struct ClosedHooksNotices(pub(crate) StateDb);

impl Global for ClosedHooksNotices {}

impl ClosedHooksNotices {
    fn has(&self, session: &SessionId) -> bool {
        let sql = "SELECT 1 FROM closed_hooks_notices WHERE session = ?";
        !self.0.query(sql, [session.as_str()], |_| Ok(())).is_empty()
    }

    fn add(&self, session: &SessionId) {
        self.0.execute(
            "INSERT OR IGNORE INTO closed_hooks_notices (session) VALUES (?)",
            [session.as_str()],
        );
        self.0.execute(
            &format!(
                "DELETE FROM closed_hooks_notices WHERE rowid <= \
                 (SELECT max(rowid) FROM closed_hooks_notices) - {CLOSED_MOST}"
            ),
            [],
        );
    }
}

/// What stands above the composer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stands {
    Nothing,
    Notice,
    /// The room of a notice that went while the conversation needed it to
    /// stay where it is.
    Room,
}

/// What the conversation does as the notice is settled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Conversation {
    Stays,
    /// It scrolls to a message sent now, if its end was in view.
    FollowsAMessage,
}

pub(super) struct HooksNotice {
    settings: Entity<RhoSettings>,
    /// Whether the session skips its project's hooks, as it was last read;
    /// `None` until then, as while a turn runs.
    skips: Option<bool>,
    closed: bool,
    stands: Stands,
    read: Task<()>,
}

impl HooksNotice {
    pub(super) fn new(
        settings: Entity<RhoSettings>,
        session: &SessionId,
        cx: &mut Context<'_, SessionView>,
    ) -> Self {
        cx.observe(&settings, |_, _, cx| cx.notify()).detach();
        Self {
            settings,
            skips: None,
            closed: cx.global::<ClosedHooksNotices>().has(session),
            stands: Stands::Nothing,
            read: Task::ready(()),
        }
    }
}

impl SessionView {
    /// Reads whether the session, loaded now, skips its project's hooks.
    pub(super) fn read_skipped_hooks(&mut self, cx: &mut Context<'_, Self>) {
        let Some(notice) = &mut self.hooks_notice else {
            return;
        };
        let (daemon, session) = (self.daemon.clone(), self.session.id().clone());
        notice.read = cx.spawn(async move |this, cx| {
            let Ok(report) = daemon.session_report::<SessionHooksReport>(&session).await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                if let Some(notice) = &mut this.hooks_notice {
                    notice.skips = Some(report.skipped_untrusted.is_some());
                    cx.notify();
                }
            });
        });
    }

    /// Whether the session was last read to skip its project's hooks.
    #[cfg(test)]
    pub(crate) fn skips_hooks(&self) -> bool {
        self.hooks_notice
            .as_ref()
            .is_some_and(|notice| notice.skips == Some(true))
    }

    /// Has the notice come or go, if it should and `conversation` lets it.
    pub(super) fn settle_hooks_notice(
        &mut self,
        conversation: Conversation,
        window: &mut Window,
        cx: &Context<'_, Self>,
    ) {
        let drawn = self.loading.drawn(&self.session).unwrap_or_default();
        let Some(notice) = &mut self.hooks_notice else {
            return;
        };
        let switch = notice.settings.read(cx).hook_switch(&self.cwd.machine);
        // Who turned it off has answered; Settings has the way back.
        let unset = switch == HookSwitch::Unset;
        // Rho's own card says it before a report can, in a first turn.
        let skips = notice.skips.unwrap_or_else(|| {
            (drawn.iter())
                .any(|entry| matches!(entry, Entry::Notice(card) if card.says_hooks_are_off()))
        });
        let wanted = skips && unset && !notice.closed;
        notice.stands = match (wanted, notice.stands) {
            (true, Stands::Notice | Stands::Room) => Stands::Notice,
            (false, Stands::Nothing) => Stands::Nothing,
            (true, Stands::Nothing) | (false, Stands::Notice | Stands::Room) => {
                let follows = conversation == Conversation::FollowsAMessage
                    && !self.transcript.scroller().read(cx).is_scrolled_up();
                let takes = if wanted {
                    (HEIGHT + space::SIBLING).to_pixels(window.rem_size())
                } else {
                    Pixels::ZERO
                };
                let free = if drawn.is_empty() || follows {
                    Some(true)
                } else {
                    self.transcript.has_room(takes, cx)
                };
                if free.is_none() {
                    cx.on_next_frame(window, |_, _, cx| cx.notify());
                }
                match (wanted, free == Some(true)) {
                    (true, true) => Stands::Notice,
                    (false, false) => Stands::Room,
                    (true, false) | (false, true) => Stands::Nothing,
                }
            }
        };
    }

    pub(super) fn render_hooks_notice(&self, cx: &Context<'_, Self>) -> Option<AnyElement> {
        let notice = self.hooks_notice.as_ref()?;
        match notice.stands {
            Stands::Nothing => return None,
            Stands::Room => {
                return Some(div().flex_none().h(HEIGHT).into_any_element());
            }
            Stands::Notice => {}
        }
        let machine = &self.cwd.machine;
        let problem = notice.settings.read(cx).hook_trust_problem(machine);
        let failed = problem.is_some();
        let says = problem.map_or_else(
            || SharedString::from("Project hooks are off"),
            |why| format!("Couldn't trust hooks: {why}").into(),
        );
        let trust = Button::new("hooks-notice-trust")
            .outline()
            .with_size(TOOL)
            .label("Trust hooks…")
            .on_click(cx.listener(|this, _, window, cx| {
                let machine = this.cwd.machine.clone();
                let place = place(&machine, &this.machines.read(cx).label(&machine));
                if let Some(notice) = &this.hooks_notice {
                    ask_to_trust_hooks(&place, machine, notice.settings.clone(), window, cx);
                }
            }));
        let close = Button::new("hooks-notice-close").on_click(cx.listener(|this, _, _, cx| {
            cx.global::<ClosedHooksNotices>().add(this.session.id());
            if let Some(notice) = &mut this.hooks_notice {
                notice.closed = true;
                cx.notify();
            }
        }));
        // One line, as its height is fixed.
        let line = div()
            .id("hooks-notice-line")
            .truncate()
            .child(says.clone())
            .when(failed, |line| {
                let says = says.clone();
                line.tooltip(move |window, cx| Tooltip::new(says.clone()).build(window, cx))
            });
        let mark = (Lucide::TriangleAlert, cx.theme().warning);
        let row = notice_row("hooks-notice", mark, says, line, Some(trust), close, cx);
        Some(row.flex_none().h(HEIGHT).into_any_element())
    }
}
