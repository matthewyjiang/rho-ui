//! Installing a runtime's program beside a message that it is missing: a
//! draft whose session was refused, a failed turn's card and the settings
//! panel's Child Sessions. The model list has its own row for it
//! ([`super::install`]), and every place shows the same install.
//!
//! rho says that the program is missing only in words, in a refusal or a
//! turn's error, so an [`InstallNotice`] reads the runtimes instead, which
//! say what the daemon offers to install. One that offers nothing leaves
//! the message alone.

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    popover::Popover,
    scroll::ScrollableElement as _,
    v_flex, ActiveTheme as _, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, rems, AnyElement, App, ClickEvent, Context, Entity, EventEmitter, InteractiveElement as _,
    IntoElement, ParentElement as _, SharedString, Styled as _, Subscription, Task, Window,
};
use rho_ui_core::{Daemon, Runtime, RuntimeInfo};

use super::install::{Attempt, Failure, InstallChanged, InstallFocus, Offer, RuntimeInstalls};
use super::{Availability, Fetched};
use crate::design::{problem_line, space, TOOL};
use crate::machines::MachineId;
use crate::previews;
use crate::updates::control_name;

/// The width of what an installer printed, where the window has room.
const OUTPUT_WIDTH: gpui_kit::Rems = gpui_kit::Rems(28.);

/// Whether a runtime that a message says can't run could after an install,
/// and the way to that install. The view that shows the message makes one
/// and drops it with the message.
pub(crate) struct InstallNotice {
    /// Starts the IDs of its elements.
    place: &'static str,
    runtime: Runtime,
    machine: MachineId,
    daemon: Daemon,
    installs: Entity<RuntimeInstalls>,
    found: Found,
    focus: InstallFocus,
    /// The first read of the runtimes, until it answers.
    read: Option<Task<()>>,
    _installs: Subscription,
}

/// What the daemon's list says of the runtime.
enum Found {
    /// Nothing an install changes, as far as is known.
    Nothing,
    /// The daemon can install it; a person can with this command.
    Install(SharedString),
    /// It was installed, and still can't run for this reason.
    Lacks(SharedString),
}

/// The install a notice waited for worked.
pub(crate) struct Installed {
    /// Whether sessions can run on the runtime now.
    pub(crate) runs: bool,
}

impl EventEmitter<Installed> for InstallNotice {}

impl InstallNotice {
    /// For a message in `place` that `runtime` couldn't run a session of
    /// `daemon`, on `machine`.
    pub(crate) fn new(
        place: &'static str,
        runtime: Runtime,
        machine: MachineId,
        daemon: Daemon,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        let installs = RuntimeInstalls::shared(cx);
        let changed = cx.subscribe_in(&installs, window, Self::on_install_changed);
        let asked = daemon.clone();
        let read = cx.spawn(async move |this, cx| {
            let listed = asked.list_runtimes().await;
            let _ = this.update(cx, |this, cx| {
                this.read = None;
                // One that couldn't be read leaves the message alone.
                if let Ok(Some(runtimes)) = listed {
                    if let Some(command) = this.info(&runtimes).and_then(RuntimeInfo::install) {
                        this.found = Found::Install(command.to_owned().into());
                        cx.notify();
                    }
                }
            });
        });
        Self {
            place,
            runtime,
            machine,
            daemon,
            installs,
            found: Found::Nothing,
            focus: InstallFocus::new(cx),
            read: Some(read),
            _installs: changed,
        }
    }

    fn info<'a>(&self, runtimes: &'a [RuntimeInfo]) -> Option<&'a RuntimeInfo> {
        (runtimes.iter()).find(|info| info.runtime() == self.runtime)
    }

    /// Whether it is about `runtime` on `daemon`'s connection.
    pub(crate) fn is_about(&self, runtime: Runtime, daemon: &Daemon) -> bool {
        self.runtime == runtime && self.daemon.is_same_connection(daemon)
    }

    /// Shows an install on the connection as it stands now, and once one
    /// worked, what the runtimes listed after it say: a list asked for
    /// earlier says what was so before.
    fn on_install_changed(
        &mut self,
        _: &Entity<RuntimeInstalls>,
        event: &InstallChanged,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if !event.on.is_of(&self.daemon) {
            return;
        }
        cx.notify();
        if let Some(Fetched::Listed(runtimes, _)) = &event.listed {
            let waited = self.read.take().is_some() || matches!(self.found, Found::Install(_));
            let Some(info) = self.info(runtimes).filter(|_| waited) else {
                return;
            };
            self.found = match (info.install(), info.unavailable()) {
                (Some(command), _) => Found::Install(command.to_owned().into()),
                (None, Some(why)) => Found::Lacks(why.to_owned().into()),
                (None, None) => Found::Nothing,
            };
            match self.found {
                Found::Install(_) => {}
                Found::Nothing => cx.emit(Installed { runs: true }),
                Found::Lacks(_) => cx.emit(Installed { runs: false }),
            }
        } else {
            self.focus.keep(self.attempt(cx).as_ref(), window, cx);
        }
    }

    fn attempt(&self, cx: &App) -> Option<Attempt> {
        (self.installs.read(cx)).attempt(&self.daemon, self.runtime)
    }

    /// The way on from the message: Install, how it goes, or what is
    /// missing still, with `beside`, the message's own buttons.
    pub(crate) fn render(
        &self,
        beside: Vec<Button>,
        availability: Availability,
        cx: &App,
    ) -> Option<AnyElement> {
        match &self.found {
            Found::Nothing => way_on(beside),
            Found::Lacks(why) => {
                let id = SharedString::from(format!("{}-install-lacks", self.place));
                Some(
                    v_flex()
                        .gap(space::PART)
                        .child(problem_line(id, why.clone(), cx))
                        .children(way_on(beside))
                        .into_any_element(),
                )
            }
            Found::Install(command) => {
                let (installs, daemon) = (self.installs.clone(), self.daemon.clone());
                let runtime = self.runtime;
                let row = InstallRow {
                    place: self.place,
                    offer: Offer {
                        runtime: self.runtime,
                        command: command.clone(),
                        attempt: self.attempt(cx),
                    },
                    machine: Some(self.machine.clone()),
                    availability,
                    focus: self.focus.clone(),
                };
                Some(row.render(
                    beside,
                    move |_, _, cx| {
                        installs.update(cx, |installs, cx| {
                            installs.start(runtime, daemon.clone(), cx);
                        });
                    },
                    cx,
                ))
            }
        }
    }
}

/// A message's own buttons, if any, at the end of the row under it.
pub(crate) fn way_on(buttons: Vec<Button>) -> Option<AnyElement> {
    let row = h_flex().flex_wrap().justify_end().gap(space::PART);
    (!buttons.is_empty()).then(|| row.children(buttons).into_any_element())
}

/// The row under a message that installs the program it says is missing.
pub(super) struct InstallRow {
    /// Starts the IDs of its elements.
    pub(super) place: &'static str,
    pub(super) offer: Offer,
    /// Where it installs, once known, which the button's accessible name
    /// says.
    pub(super) machine: Option<MachineId>,
    pub(super) availability: Availability,
    pub(super) focus: InstallFocus,
}

impl InstallRow {
    /// The row, whose button does `start`, with `beside` at its end, and
    /// over it why the last try failed.
    pub(super) fn render(
        &self,
        beside: Vec<Button>,
        start: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
        cx: &App,
    ) -> AnyElement {
        let Self {
            place,
            offer,
            machine,
            availability,
            focus,
        } = self;
        let (place, availability) = (*place, *availability);
        let name = previews::label(offer.runtime, cx);
        let says = Attempt::says(offer.attempt.as_ref(), &name);
        let whole = match machine {
            Some(machine) => control_name(&says, machine, cx),
            None => says.clone().into(),
        };
        let id = SharedString::from(format!("{place}-install"));
        let failure = offer.failure();
        // Beside the message's own Retry, a bare one could be either's.
        let tells_apart = failure.is_some() && !beside.is_empty();
        let start = offer
            .start_button(id, whole, availability, focus)
            .when(tells_apart, |button| button.label(says))
            .on_click(start);
        v_flex()
            .gap(space::PART)
            .children(failure.map(|failure| {
                let id = SharedString::from(format!("{place}-install-failed"));
                problem_line(id, failure.why.clone(), cx)
            }))
            .child(
                h_flex()
                    .flex_wrap()
                    .justify_end()
                    .gap(space::PART)
                    .child(
                        // The buttons an install takes away: `beside` stays,
                        // and keeps the keyboard.
                        h_flex()
                            .track_focus(&focus.row)
                            // A press beside them leaves the keyboard where
                            // it is.
                            .on_any_mouse_down(|_, window, _| window.prevent_default())
                            .flex_wrap()
                            .justify_end()
                            .gap(space::PART)
                            .child(start)
                            .children(
                                failure
                                    .map(|failure| failure_buttons(place, &offer.command, failure)),
                            ),
                    )
                    .children(beside),
            )
            .into_any_element()
    }
}

/// What helps after an install failed: the command that does it by hand,
/// and what the installer printed, which opens over the rest, as it can be
/// long. `place` starts their IDs.
pub(crate) fn failure_buttons(
    place: &'static str,
    command: &SharedString,
    failure: &Failure,
) -> impl IntoElement {
    let id = |part: &str| SharedString::from(format!("{place}-install-{part}"));
    let printed = id("printed");
    let details = failure.output.clone().map(|output| {
        Popover::new(id("details"))
            .trigger(
                Button::new(id("output"))
                    .ghost()
                    .with_size(TOOL)
                    .label("Details"),
            )
            .content(move |_, window, cx| {
                installer_output(printed.clone(), output.clone(), window, cx)
            })
    });
    h_flex()
        .gap(space::PART)
        .child(super::install::copy_command(id("copy"), command))
        .children(details)
}

/// What an installer printed, which scrolls, no larger than the window
/// has room for.
fn installer_output(
    id: SharedString,
    output: SharedString,
    window: &Window,
    cx: &App,
) -> impl IntoElement {
    let room = window.viewport_size();
    let tallest = rems(14.)
        .to_pixels(window.rem_size())
        .min(room.height * 0.5);
    div()
        .id(id)
        .test_support()
        .w(OUTPUT_WIDTH)
        .max_w(room.width * 0.85)
        .font_family(cx.theme().mono_font_family.clone())
        .text_xs()
        .child(v_flex().max_h(tallest).child(output).overflow_y_scrollbar())
}
