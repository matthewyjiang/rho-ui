//! What updates Rho on a machine, beside each message that asks for it.

use gpui_kit::component::{button::Button, Sizable as _};
use gpui_kit::{
    div, rems, App, Entity, Global, InteractiveElement as _, IntoElement, ParentElement as _,
    RenderOnce, SharedString, Styled as _, TestSupportExt as _, Window,
};

use super::{dialog, Updates};
use crate::{
    machines::MachineId,
    rho_install::{render_by_hand, render_check_failed},
};

/// The most room why a check failed takes beside a message: 352 px at a
/// 16 px rem, which leaves the message 280 px of the settings dialog's row,
/// and wraps the longest of rho-ui's own reasons once.
const CHECK_FAILED_REMS: f32 = 22.;

/// The app's updates, for the messages all over it that ask for one.
pub(crate) struct AppUpdates(pub(crate) Entity<Updates>);

impl Global for AppUpdates {}

/// What updates Rho on a machine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Remedy {
    /// The Updates dialog, which offers it or says how it is going.
    Dialog,
    /// A switch to the beta, which the same dialog asks about.
    Switch,
    /// Its daemon, which can't tell whether a newer Rho is out, so the
    /// dialog has no row for it.
    Daemon,
    /// The check for a newer Rho again: it failed, this being why, and an
    /// update would too.
    Check(SharedString),
    /// This command, in a terminal there.
    ByHand(SharedString),
    /// Nothing to offer: it is updated, or a check of it is under way.
    Nothing,
}

/// The accessible name of `action`, a control's visible label, on `machine`;
/// see [`crate::machines::Machines::control_name`].
pub(crate) fn control_name(action: &str, machine: &MachineId, cx: &App) -> SharedString {
    let updates = cx.global::<AppUpdates>().0.read(cx);
    updates.machines.read(cx).control_name(action, machine)
}

/// Goes with a message that asks to update Rho on a machine: Update…,
/// which opens the Updates dialog on it, Switch…, or why the check for a newer one
/// failed, or where Rho UI can't update it, the command that does; nothing
/// once it is updated. It redraws the view it is in as the updates change.
#[derive(IntoElement)]
pub(crate) struct UpdateRho {
    id: SharedString,
    machine: MachineId,
}

impl UpdateRho {
    /// For `machine`, with the message `place` names among those on screen:
    /// its element ID is `{place}-update`.
    pub(crate) fn new(place: &str, machine: &MachineId) -> Self {
        Self {
            id: format!("{place}-update").into(),
            machine: machine.clone(),
        }
    }
}

impl RenderOnce for UpdateRho {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self { id, machine } = self;
        // What keyed state notifies redraws the view it is in.
        window.use_keyed_state(SharedString::from(format!("{id}-follows")), cx, |_, cx| {
            let updates = cx.global::<AppUpdates>().0.clone();
            cx.observe(&updates, |_, _, cx| cx.notify())
        });
        let updates = cx.global::<AppUpdates>().0.clone();
        let button = |label: &'static str, cx: &App| {
            Button::new(id.clone())
                .outline()
                .small()
                .label(label)
                .accessibility_label(control_name(label, &machine, cx))
        };
        // A row of its own, so a column doesn't stretch the button.
        let row = |button: Button| div().flex().flex_shrink_0().child(button);
        let remedy = updates.read(cx).remedy(&machine, cx);
        match remedy {
            Remedy::Dialog => {
                let button = button("Update…", cx);
                row(button.on_click(move |_, window, cx| dialog::open_on(&machine, window, cx)))
                    .into_any_element()
            }
            Remedy::Switch => {
                let button = button("Switch…", cx);
                row(button.on_click(|_, window, cx| dialog::switch_to_beta(window, cx)))
                    .into_any_element()
            }
            Remedy::Daemon => {
                let button = button("Update", cx);
                let installs = updates.read(cx).installs.clone();
                row(button.on_click(move |_, _, cx| {
                    installs.update(cx, |installs, cx| installs.update(&machine, cx));
                }))
                .into_any_element()
            }
            Remedy::Check(why) => {
                let retry = control_name("Retry", &machine, cx);
                let updates = updates.read(cx);
                let label = updates.machines.read(cx).label(&machine);
                render_check_failed(&updates.installs, &machine, &label, &why, retry, cx)
                    .max_w(rems(CHECK_FAILED_REMS))
                    .id(id)
                    .test_support()
                    .into_any_element()
            }
            Remedy::ByHand(command) => {
                let copy = control_name("Copy", &machine, cx);
                render_by_hand(&machine, &command, copy, cx)
                    .id(id)
                    .test_support()
                    .into_any_element()
            }
            Remedy::Nothing => div().into_any_element(),
        }
    }
}
