//! What a row says of a machine rho-ui can't reach: a moon after the
//! machine's name while it is asleep, and on a session another machine's
//! session started, a pill naming the machine it runs on ("on mac"), with
//! its moon, "unreachable", or "detached" once the two machines were
//! unlinked.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{h_flex, ActiveTheme as _, Icon, Sizable as _, Theme};
use gpui_kit::{
    AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _,
};

use super::SidebarView;
use crate::design::{pill, Pill as _};
use crate::machines::{KnownDaemons, MachineId, MachineTag, Machines, Presence};
use crate::session_list::Row;

/// The moon that says a machine is asleep, after its name.
pub(super) fn moon(theme: &Theme) -> Icon {
    Icon::new(Lucide::Moon)
        .with_size(pill::ICON)
        .text_color(theme.muted_foreground)
}

/// Whether machine `id` is there, as its mark says.
pub(super) fn presence(machines: &Machines, id: &MachineId, cx: &App) -> Presence {
    machines.presence(id, KnownDaemons::of(id, cx).as_ref())
}

impl SidebarView {
    /// Machine `id`'s tag beside a row on it, with more than one machine,
    /// marked asleep while it is.
    pub(super) fn tag_of(machines: &Machines, id: &MachineId, cx: &App) -> Option<MachineTag> {
        let tag = machines.tag(id)?;
        let asleep = matches!(presence(machines, id, cx), Presence::Asleep(_));
        Some(MachineTag { asleep, ..tag })
    }

    /// "on mac": the pill on `row` when its session runs on another machine
    /// than the session that started it, with the machine's icon, then how
    /// it is away, if it is: a moon, "unreachable", or "detached" once the
    /// starting machine hears no more of it. A machine rho-ui doesn't reach
    /// is named as the starting machine names it.
    pub(super) fn machine_pill(&self, row: &Row, cx: &App) -> Option<AnyElement> {
        let parent = row.parent.as_ref()?;
        let machine = &row.id.machine;
        if parent.id.machine == *machine {
            return None;
        }
        let theme = cx.theme();
        let machines = self.machines.read(cx);
        let label: SharedString = match (machine.linked_daemon(), &row.heard) {
            (Some(_), Some(heard)) => heard.machine.as_ref().into(),
            _ => machines.label(machine),
        };
        let presence = presence(machines, machine, cx);
        let detached = row
            .heard
            .as_ref()
            .is_some_and(|heard| heard.detached_since.is_some());
        let (state, spoken) = if detached {
            (Some("detached"), Some("detached"))
        } else {
            match presence {
                Presence::Asleep(_) => (None, Some("asleep")),
                Presence::UnreachableSince(_) => (Some("unreachable"), Some("unreachable")),
                Presence::Online | Presence::Down(_) => (None, None),
            }
        };
        let words = format!("on {label}");
        let aria = match spoken {
            Some(spoken) => format!("{words}, {spoken}"),
            None => words.clone(),
        };
        Some(
            h_flex()
                .id(SharedString::from(format!("{}-machine", row.element_id)))
                .test_support()
                .aria_label(SharedString::from(aria))
                .flex_shrink_0()
                .pill(theme)
                .border_1()
                .border_color(theme.border)
                .text_color(theme.muted_foreground)
                .child(Icon::new(machines.icon(machine)).with_size(pill::ICON))
                .child(words)
                .children(
                    (matches!(presence, Presence::Asleep(_)) && !detached).then(|| moon(theme)),
                )
                .children(state.map(|state| format!("· {state}")))
                .into_any_element(),
        )
    }
}
