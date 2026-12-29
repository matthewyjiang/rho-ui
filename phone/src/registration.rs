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

#[derive(Clone, Copy, PartialEq)]
enum Failure {
    Retry,
    Refused,
}

// Keep a single writer per pairing. Completing a superseded write still changes
// what we own, so reconcile the latest intent only after recording its answer.
#[derive(Default)]
struct Delivery {
    active: bool,
    refused: bool,
    attempt: u64,
    sent: Option<Goal>,
}

impl Delivery {
    fn start(&mut self, next: &Goal) -> Option<u64> {
        if self.sent.as_ref() != Some(next) {
            self.sent = None;
            self.refused = false;
        }
        if self.active || self.sent.is_some() || *next == Goal::Wait {
            return None;
        }
        self.active = true;
        self.attempt += 1;
        self.sent = Some(next.clone());
        Some(self.attempt)
    }

    fn finish(&mut self, result: Result<(), Failure>) {
        self.active = false;
        self.refused = result == Err(Failure::Refused) && matches!(self.sent, Some(Goal::Send(_)));
    }

    fn retry(&mut self, attempt: u64) {
        if self.attempt == attempt {
            self.sent = None;
        }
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
        assert!(
            delivery
                .start(&goal(true, Permission::Unknown, Some("first")))
                .is_none()
        );
        delivery.start(&allowed).unwrap();
        assert!(delivery.start(&denied).is_none());
        delivery.finish(Err(Failure::Refused));
        assert!(!delivery.refused);
        assert!(matches!(denied, Goal::Stop));
        delivery.start(&denied).unwrap();
        delivery.finish(Err(Failure::Refused));
        assert!(!delivery.refused);
        delivery.start(&allowed).unwrap();
        let renewed = goal(true, Permission::Granted, Some("next"));
        assert!(delivery.start(&renewed).is_none());
        delivery.finish(Err(Failure::Refused));
        assert!(!delivery.refused);
        let failed = delivery.start(&renewed).unwrap();
        assert!(delivery.start(&Goal::Wait).is_none());
        assert!(delivery.start(&renewed).is_none());
        delivery.finish(Err(Failure::Retry));
        assert!(!delivery.refused);
        let retry = delivery.start(&renewed).unwrap();
        delivery.finish(Err(Failure::Retry));
        assert!(!delivery.refused);
        delivery.retry(retry);
        delivery.start(&renewed).unwrap();
        delivery.finish(Err(Failure::Refused));
        assert!(delivery.start(&renewed).is_none());
        assert!(delivery.refused);
        delivery.start(&allowed).unwrap();
        delivery.finish(Ok(()));
        assert!(!delivery.refused);
        delivery.retry(failed);
        assert!(delivery.start(&allowed).is_none());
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
    let checked = saved.push_on;
    Some(
        view().child(
            switch()
                .checked(checked)
                .disabled(registration.asking.get())
                .on_change(move |next: &bool| {
                    registration.toggle(live, saved.clone(), pairing, *next, problem);
                })
                .flex_row_reverse()
                .justify_between()
                .min_h(px(60.))
                .items_center()
                .gap_2()
                .track_style(|s| {
                    s.w(px(44.))
                        .p(px(2.))
                        .rounded_full()
                        .bg(|| theme().input)
                        .checked(|s| s.bg(|| theme().primary))
                })
                .thumb_style(move |s| {
                    s.size(px(20.))
                        .rounded_full()
                        .bg(move || {
                            if dark() && !checked {
                                white().into()
                            } else {
                                theme().primary_foreground
                            }
                        })
                        .shadow_sm()
                        .checked(|s| s.translate_x(px(20.)))
                })
                .child(label().flex_1()),
        ),
    )
}
