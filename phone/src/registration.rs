#[cfg(target_os = "ios")]
mod apple;
#[cfg(any(
    test,
    all(
        target_os = "ios",
        not(target_abi = "sim"),
        not(target_arch = "x86_64")
    )
))]
mod environment;
#[cfg(target_os = "ios")]
mod sync;
#[cfg(target_os = "ios")]
pub(crate) use sync::Registration;

#[derive(Clone, Copy, PartialEq)]
enum Permission {
    Unknown,
    Denied,
    Granted,
}

#[derive(Clone, PartialEq)]
enum Goal {
    Wait,
    Stop,
    Send(String),
}

fn goal(enabled: bool, permission: Permission, token: Option<&str>) -> Goal {
    if !enabled || permission == Permission::Denied {
        return Goal::Stop;
    }
    match (permission, token) {
        (Permission::Granted, Some(token)) => Goal::Send(token.to_owned()),
        _ => Goal::Wait,
    }
}

// Keep a single writer per pairing. Completing a superseded write still changes
// what we own, so reconcile the latest intent only after recording its answer.
#[derive(Default)]
struct Delivery {
    active: bool,
    settled: Option<Goal>,
}

impl Delivery {
    fn start(&mut self, next: &Goal) -> bool {
        if self.settled.as_ref() != Some(next) {
            self.settled = None;
        }
        if self.active || self.settled.is_some() || *next == Goal::Wait {
            return false;
        }
        self.active = true;
        true
    }

    fn finish(&mut self, sent: Goal) {
        self.active = false;
        self.settled = Some(sent);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A denial while registering must clean up, then Settings can restore
    /// the saved choice. APNs may replace the token while that write runs.
    #[test]
    fn permission_and_token_changes_during_delivery() {
        let mut delivery = Delivery::default();
        let allowed = goal(true, Permission::Granted, Some("first"));
        let denied = goal(true, Permission::Denied, Some("first"));
        assert!(!delivery.start(&goal(true, Permission::Unknown, Some("first"))));
        assert!(delivery.start(&allowed));
        assert!(!delivery.start(&denied));
        delivery.finish(allowed.clone());
        assert!(matches!(denied, Goal::Stop));
        assert!(delivery.start(&denied));
        delivery.finish(denied);
        assert!(delivery.start(&allowed));
        let renewed = goal(true, Permission::Granted, Some("next"));
        assert!(!delivery.start(&renewed));
        delivery.finish(allowed);
        assert!(delivery.start(&renewed));
        delivery.finish(renewed.clone());
        assert!(!delivery.start(&renewed));
        assert!(!delivery.start(&Goal::Wait));
        assert!(delivery.start(&renewed));
    }
}

#[cfg(target_os = "ios")]
pub(crate) fn row(
    live: crate::live::Live,
    machine: &crate::live::LiveMachine,
    problem: nsh_core::prelude::Signal<Option<&'static str>>,
) -> Option<nsh_core::prelude::View> {
    use crate::design::{BODY, Icon, SMALL, icon, ink, quiet};
    use nsh_base::{button, switch, theme};
    use nsh_core::prelude::*;
    let registration = live.registration;
    let client = live.client.get();
    let saved = machine.saved.clone();
    let pairing = client.machine_pairing(&saved.id)?;
    let label = || text("Notifications").text_color(ink).text_size(BODY);
    if !saved.push_on
        && machine.state == rho_mobile_core::ConnectionState::Connected
        && !client.sends_push(&saved.id)
    {
        return Some(
            view()
                .flex_row()
                .flex_wrap()
                .items_center()
                .min_h(px(60.))
                .justify_between()
                .gap_2()
                .child(label())
                .child(text("Unavailable").text_size(SMALL).text_color(quiet)),
        );
    }
    if registration.permission.get() == Permission::Denied {
        return Some(
            view().child(
                button()
                    .on_press(apple::settings)
                    .flex_row()
                    .flex_wrap()
                    .justify_between()
                    .items_center()
                    .gap_2()
                    .min_h(px(60.))
                    .child(label())
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .child(
                                text("Off in iOS Settings")
                                    .text_color(|| theme().primary)
                                    .text_size(SMALL),
                            )
                            .child(icon(Icon::Folded, 18., quiet)),
                    ),
            ),
        );
    }
    Some(
        view().child(
            switch()
                .checked(saved.push_on)
                .disabled(registration.asking.get())
                .on_change(move |next: &bool| {
                    problem.set(
                        registration
                            .toggle(live, &saved, pairing, *next)
                            .err()
                            .map(|()| "Couldn’t save notifications."),
                    );
                })
                .flex_row()
                .justify_between()
                .min_h(px(60.))
                .items_center()
                .gap_2()
                .track_style(|s| {
                    s.w(px(44.))
                        .p(px(2.))
                        .rounded_full()
                        .bg(|| theme().muted)
                        .checked(|s| s.bg(|| theme().primary))
                })
                .thumb_style(|s| {
                    s.size(px(20.))
                        .rounded_full()
                        .bg(|| theme().background)
                        .shadow_sm()
                        .checked(|s| s.translate_x(px(20.)))
                })
                .child(label().flex_1()),
        ),
    )
}
