//! A step whose machine's daemon doesn't answer.

use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{rems, AnyElement, App, IntoElement as _, ParentElement as _, Styled as _};

use super::{machines, problem, Ui};
use crate::{
    machines::{DaemonAction, MachineStatus},
    updates::UpdateRho,
};

impl Ui {
    /// `primary`, unless the machine's daemon doesn't answer though rho is
    /// there: then why, and what connects it again.
    pub(super) fn or_unreachable(&self, primary: Button, cx: &App) -> AnyElement {
        let onboarding = self.onboarding.read(cx);
        let Some((why, action)) = onboarding.unreachable(&self.machine, cx) else {
            return primary.into_any_element();
        };
        let machines = onboarding.machines.clone();
        let (connect, _) = machines.read(cx).connect_label(&self.machine);
        let status = machines.read(cx).status(&self.machine);
        let older = matches!(status, Some(MachineStatus::OlderRho { .. }));
        v_flex()
            .items_center()
            .gap(rems(1.25))
            .child(problem(why, cx))
            .when_some(action, |this, action| {
                let label = match action {
                    DaemonAction::Restart(_) => "Restart Rho…",
                    _ => connect,
                };
                this.child(
                    Button::new("onboarding-retry")
                        .primary()
                        .label(label)
                        .on_click(move |_, _, cx| machines::ask(&machines, action.clone(), cx)),
                )
            })
            .when(older, |this| {
                this.child(UpdateRho::new("onboarding", &self.machine))
            })
            .into_any_element()
    }
}
