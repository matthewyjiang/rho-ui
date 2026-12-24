//! What the empty page shows while rho-ui can't reach the machine whose
//! daemon it follows, as a page of `rho-ui serve` its server: that it is
//! trying again, or why it can't, such as an address without its key, as a
//! bookmark is. The sidebar says so too, but a phone shows it closed.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::Button,
    empty::{Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyMedia, EmptyTitle},
    Icon,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, AnyElement, App, Entity, InteractiveElement as _, IntoElement as _, ParentElement as _,
    Styled as _,
};
use rho_ui_core::server;

use crate::machines::{self, DaemonAction, Down, MachineId, MachineStatus, Machines};

/// What the notice says.
#[derive(Debug, PartialEq, Eq)]
struct Notice {
    icon: Lucide,
    title: String,
    text: Option<String>,
    /// Whether trying again may help.
    retry: bool,
}

impl Notice {
    /// What the page says of the machine whose daemon rho-ui follows, if it
    /// can't reach it.
    fn of(machines: &Machines) -> Option<Self> {
        let machine = MachineId::local();
        let name = machines.label(&machine);
        let away = |title: String, text: Option<String>| Self {
            icon: Lucide::Unplug,
            title,
            text,
            retry: true,
        };
        if let Some(outage) = machines.said_outage(&machine) {
            return Some(match outage.down() {
                Down::Stalled | Down::Dropped => away(format!("Reconnecting to {name}…"), None),
                Down::Silent => away(format!("Waiting on {name}…"), None),
                Down::NoRho => away(
                    format!("Rho isn't running on {name}"),
                    Some("Reconnect starts it.".to_owned()),
                ),
            });
        }
        Some(match machines.status(&machine)? {
            MachineStatus::Failed(crate::machines::Failure { why, .. })
                if server::refused_page(why) =>
            {
                let (title, text) = why.split_once(". ").unwrap_or((why, ""));
                Self {
                    icon: Lucide::KeyRound,
                    title: title.to_owned(),
                    text: Some(text.to_owned()),
                    retry: false,
                }
            }
            MachineStatus::Offline(why)
            | MachineStatus::Failed(crate::machines::Failure { why, .. }) => {
                away(format!("Can't reach {name}"), Some(why.to_string()))
            }
            MachineStatus::Stopped => {
                let on = machines
                    .tag(&machine)
                    .map_or_default(|_| format!(" on {name}"));
                away(format!("Rho{on} is stopped"), None)
            }
            _ => return None,
        })
    }
}

/// [`Notice::of`] `machines`, as the empty main pane shows it.
pub(super) fn render(machines: &Entity<Machines>, cx: &App) -> Option<AnyElement> {
    let notice = Notice::of(machines.read(cx))?;
    let (label, icon) = machines.read(cx).connect_label(&MachineId::local());
    let machines = machines.clone();
    let empty = Empty::new()
        .h_full()
        .header(
            EmptyHeader::new()
                .media(EmptyMedia::new().child(Icon::new(notice.icon)))
                .title(EmptyTitle::new().child(notice.title))
                .when_some(notice.text, |header, text| {
                    header.description(EmptyDescription::new().child(text))
                }),
        )
        .when(notice.retry, |empty| {
            let retry = Button::new("server-notice-retry")
                .outline()
                .icon(icon)
                .label(label)
                .on_click(move |_, _, cx| {
                    machines::ask(&machines, DaemonAction::Connect(MachineId::local()), cx);
                });
            empty.child(EmptyContent::new().child(retry))
        });
    let notice = div().id("server-notice").test_support().size_full();
    Some(notice.child(empty).into_any_element())
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use gpui_kit::{SharedString, WindowVisibility};
    use rho_ui_core::{DaemonTarget, ServerTarget};
    use web_time::Instant;

    use super::*;
    use crate::{
        machine_icon::MachineIcon,
        machines::{Machine, Presence},
    };

    /// A page's empty pane tells an address without its key, which trying
    /// again can't mend, from a server that is away or that failed; it says
    /// nothing while all is well.
    #[test]
    fn a_page_says_why_it_cant_reach_its_server() {
        let id = MachineId::local();
        let mut machines = Machines::default();
        machines.set(vec![Machine {
            id: id.clone(),
            label: "devbox".into(),
            icon: MachineIcon::Server,
            target: DaemonTarget::Server(ServerTarget::new("http://127.0.0.1:8765", "", "1.0.0")),
            rho: None,
            clone_folder: SharedString::default(),
        }]);
        assert_eq!(Notice::of(&machines), None, "still connecting");

        let failed = |why: &'static str| MachineStatus::Failed(why.into());
        machines.set_status(&id, failed(server::NO_KEY));
        let notice = Notice::of(&machines).expect("a missing key");
        assert_eq!(notice.title, "This address is missing its key");
        assert!(notice
            .text
            .is_some_and(|text| text.contains("rho-ui serve")));
        assert!(!notice.retry, "only a new link helps");

        machines.set_status(&id, MachineStatus::Offline("no rho there".into()));
        let notice = Notice::of(&machines).expect("a failure");
        assert_eq!(notice.text.as_deref(), Some("no rho there"));
        assert!(notice.retry);

        machines.set_status(&id, MachineStatus::Connecting);
        machines.link_down(&id, Down::Dropped, Instant::now(), Duration::ZERO);
        assert_eq!(Notice::of(&machines), None, "it dropped a moment ago");
        while !machines.count_outages(WindowVisibility::Visible) {}
        let notice = Notice::of(&machines).expect("an outage");
        assert_eq!(notice.title, "Reconnecting to devbox…");
        assert!(notice.retry, "at once, rather than at the next try");

        machines.link_down(&id, Down::NoRho, Instant::now(), Duration::ZERO);
        let notice = Notice::of(&machines).expect("no Rho");
        assert_eq!(notice.title, "Rho isn't running on devbox");
        assert_eq!(notice.text.as_deref(), Some("Reconnect starts it."));
        assert!(notice.retry, "the button it names");
        assert_eq!(machines.presence(&id, None), Presence::NoRho);
    }
}
