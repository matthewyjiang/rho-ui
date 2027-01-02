//! What the right panel lists of the session's background work, and whether
//! the session has any, or agents.

use gpui_kit::{App, Entity};
use rho_ui_core::{BackgroundKind, BackgroundStatus, BackgroundWork};

use super::SessionView;
use crate::{background::BackgroundSurface, machines::SessionKey};

impl SessionView {
    /// Only copy the ended rows that will show, not every command in a
    /// busy session on every tick. A subagent can't stop its own work.
    pub(crate) fn background_surface(view: &Entity<Self>, cx: &App) -> BackgroundSurface {
        let this = view.read(cx);
        let work: Vec<_> = this
            .listed_background(this.session.background())
            .cloned()
            .collect();
        let surface = BackgroundSurface::new(
            &work,
            this.listed_background(this.session.ended_background()),
            this.session.ended_background_dropped(),
            &this.sources(cx),
            Self::open_handler(view.downgrade()),
        );
        if !this.holds() {
            return surface;
        }
        surface.stoppable(&this.stopping, Self::stop_handler(view.downgrade()))
    }

    /// Whether Background work has anything to list, running or ended.
    pub(crate) fn has_background_work(&self) -> bool {
        let (running, ended) = (self.session.background(), self.session.ended_background());
        let mut listed = self
            .listed_background(running)
            .chain(self.listed_background(ended));
        listed.next().is_some()
    }

    /// Whether the sidebar lists a child of the session's.
    pub(crate) fn has_agents(&self) -> bool {
        !self.listed.children.is_empty()
    }

    /// The work of `work` that Background work lists: processes, workflows, and the ended subagents Agents doesn't
    /// show, as rho stops listing a run some time after it ended. One that
    /// runs shows above the composer, or here in a bot's session.
    fn listed_background<'a>(
        &'a self,
        work: &'a [BackgroundWork],
    ) -> impl DoubleEndedIterator<Item = &'a BackgroundWork> {
        let machine = self.key().machine;
        work.iter().filter(move |work| {
            let in_agents = || {
                let id = work.session()?;
                let key = SessionKey::new(machine.clone(), id);
                self.listed.children.get(&key)
            };
            work.kind() != BackgroundKind::Subagent
                || match work.status() {
                    BackgroundStatus::Running => self.bot_session().is_some(),
                    _ => in_agents().is_none(),
                }
        })
    }
}
