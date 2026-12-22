//! A surface's reads of one of a session's reports, which its daemon
//! answers between turns only: what the latest read that found it found,
//! why the latest read found nothing, and whether a read may predate the
//! daemon's load of the session, for the Context and Hooks surfaces.

use std::future::Future;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{h_flex, spinner::Spinner, ActiveTheme as _, Icon, Sizable as _};
use gpui_kit::{
    div, AnyElement, App, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    Styled as _, Task,
};
use rho_ui_core::ReportError;

use super::{message, message_with_action};
use crate::{design::space, machines::MachineId, updates::UpdateRho};

/// What a surface says in place of its report until a read finds it.
pub(super) struct Placeholder {
    /// While the first read is under way.
    pub(super) reading: &'static str,
    /// When a turn runs, as the daemon reads reports between turns only.
    pub(super) busy: &'static str,
    /// When the session's rho is too old to serve the report.
    pub(super) unserved: String,
    /// The session's machine, whose rho to update then.
    pub(super) machine: MachineId,
}

/// The reads of a report `T`, which a surface holds.
pub(super) struct ReportRead<T> {
    /// What the latest read that found it found, which shows through
    /// later reads that find nothing.
    shown: Option<T>,
    /// Why the latest read found nothing, until the next read starts.
    failed: Option<ReportError>,
    /// The read under way; a newer one replaces it.
    load: Task<()>,
    /// Whether that read hasn't landed yet.
    reading: bool,
    /// Reads landed, for UI tests.
    #[cfg(test)]
    landed: usize,
}

impl<T: 'static> ReportRead<T> {
    pub(super) fn new() -> Self {
        Self {
            shown: None,
            failed: None,
            load: Task::ready(()),
            reading: false,
            #[cfg(test)]
            landed: 0,
        }
    }

    /// Starts `read`, keeping what shows until it lands. `field` finds
    /// these reads in the surface `S` it lands in.
    pub(super) fn start<S: 'static>(
        &mut self,
        read: impl Future<Output = Result<T, ReportError>> + 'static,
        field: fn(&mut S) -> &mut Self,
        cx: &mut Context<'_, S>,
    ) {
        self.failed = None;
        self.reading = true;
        cx.notify();
        self.load = cx.spawn(async move |this, cx| {
            let read = read.await;
            let _ = this.update(cx, |surface, cx| {
                field(surface).landed(read);
                cx.notify();
            });
        });
    }

    fn landed(&mut self, read: Result<T, ReportError>) {
        self.reading = false;
        match read {
            Ok(report) => self.shown = Some(report),
            Err(error) => self.failed = Some(error),
        }
        #[cfg(test)]
        {
            self.landed += 1;
        }
    }

    /// What the latest read that found the report found.
    pub(super) fn shown(&self) -> Option<&T> {
        self.shown.as_ref()
    }

    /// Why the latest read found nothing, until the next read starts.
    pub(super) fn failed(&self) -> Option<&ReportError> {
        self.failed.as_ref()
    }

    /// Whether the latest read may have gone out before the daemon loaded
    /// the session: it found it unloaded, or it hasn't landed, so its
    /// answer may yet say so. A read once the session is loaded should
    /// replace it.
    pub(super) fn may_predate_load(&self) -> bool {
        self.reading || self.failed == Some(ReportError::NotLoaded)
    }

    /// How many reads have landed, for UI tests.
    #[cfg(test)]
    pub(super) fn landed_count(&self) -> usize {
        self.landed
    }

    /// What shows in place of the report, as `says` words it, until a read
    /// finds it.
    pub(super) fn placeholder(&self, says: Placeholder) -> AnyElement {
        let spinner = || Some(Spinner::new().into_any_element());
        match &self.failed {
            None => message(says.reading, spinner()),
            Some(ReportError::Busy) => message(says.busy, None),
            // It reads again once the session is loaded.
            Some(ReportError::NotLoaded) => {
                message("Waiting for Rho to load the session…", spinner())
            }
            Some(ReportError::Unserved) => {
                let update = UpdateRho::new("report", &says.machine).into_any_element();
                message_with_action(says.unserved, None, Some(update))
            }
            Some(ReportError::Daemon(error)) => message(error.to_string(), None),
        }
    }
}

/// Says over a report, as `id`, that it is from before the turn that runs.
pub(super) fn previous_state(id: &'static str, cx: &App) -> impl IntoElement {
    h_flex()
        .id(id)
        .test_support()
        .items_start()
        .gap(space::PART)
        .text_xs()
        .text_color(cx.theme().warning)
        .child(
            Icon::new(Lucide::TriangleAlert)
                .xsmall()
                .flex_shrink_0()
                .mt_0p5(),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child("Turn running; showing previous state."),
        )
}
