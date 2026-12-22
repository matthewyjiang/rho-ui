//! What updates Rho on a machine, beside each message that asks for it.

use gpui_kit::component::{button::Button, Sizable as _};
use gpui_kit::{
    div, App, Entity, Global, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce,
    SharedString, Styled as _, TestSupportExt as _, Window,
};

use super::{dialog, Updates};
use crate::{machines::MachineId, rho_install::render_by_hand};

/// The app's updates, for the messages all over it that ask for one.
pub(crate) struct AppUpdates(pub(crate) Entity<Updates>);

impl Global for AppUpdates {}

/// What updates Rho on a machine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Remedy {
    /// The Updates dialog, which offers it or says how it is going.
    Dialog,
    /// This command, in a terminal there.
    ByHand(SharedString),
    /// Not known yet: a check of Rho there is under way.
    Checking,
}

impl Remedy {
    pub(crate) fn of(machine: &MachineId, cx: &App) -> Self {
        cx.global::<AppUpdates>().0.read(cx).remedy(machine, cx)
    }
}

/// The button `id`, which opens the Updates dialog on `machine`: for where
/// its [`Remedy`] is [`Remedy::Dialog`].
pub(crate) fn update_button(id: impl Into<SharedString>, machine: &MachineId, cx: &App) -> Button {
    let name = control_name("Update…", machine, cx);
    let machine = machine.clone();
    Button::new(id.into())
        .outline()
        .small()
        .label("Update…")
        .accessibility_label(name)
        .on_click(move |_, window, cx| dialog::open_on(&machine, window, cx))
}

fn control_name(action: &str, machine: &MachineId, cx: &App) -> SharedString {
    let updates = cx.global::<AppUpdates>().0.read(cx);
    updates.machines.read(cx).control_name(action, machine)
}

/// Goes with a message that asks to update Rho on a machine: Update…,
/// which opens the Updates dialog on it, or where Rho UI can't update it,
/// the command that does. It redraws the view it is in as the updates
/// change.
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
        match Remedy::of(&machine, cx) {
            // A row of its own, so a column doesn't stretch the button.
            Remedy::Dialog => div()
                .flex()
                .flex_shrink_0()
                .child(update_button(id, &machine, cx))
                .into_any_element(),
            Remedy::ByHand(command) => {
                let copy = control_name("Copy", &machine, cx);
                render_by_hand(&machine, &command, copy, cx)
                    .id(id)
                    .test_support()
                    .into_any_element()
            }
            Remedy::Checking => div().into_any_element(),
        }
    }
}
