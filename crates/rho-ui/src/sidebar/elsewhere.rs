//! What a row says of a machine rho-ui can't reach: a moon after the
//! machine's name while it is asleep, and on a session another machine's
//! session started, a pill naming the machine it runs on ("on mac"), with
//! its moon, "unreachable", or "detached" once the two machines were
//! unlinked. A session a linked machine started for an outside agent
//! there, which folds under nothing here, says where it came from instead
//! ("from node0 · grok"), as its session header does.

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{h_flex, ActiveTheme as _, Icon, Sizable as _};
use gpui_kit::{
    AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _,
};

use super::SidebarView;
use crate::design::{pill, Pill as _};
use crate::machines::{moon, KnownDaemons, MachineId, MachineTag, Machines, Presence};
use crate::session_list::{Origin, Row};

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
    /// starting machine hears no more of it. A machine neither the settings
    /// nor a link names, as once the two were unlinked, is named as the
    /// starting machine last heard.
    pub(super) fn machine_pill(&self, row: &Row, cx: &App) -> Option<AnyElement> {
        let parent = row.parent.as_ref()?;
        let machine = &row.id.machine;
        if parent.id.machine == *machine {
            return None;
        }
        let theme = cx.theme();
        let machines = self.machines.read(cx);
        let label = machines
            .name(machine)
            .or_else(|| Some(row.heard.as_ref()?.machine.as_ref().into()))
            .unwrap_or_else(|| machines.label(machine));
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

impl SidebarView {
    /// "from node0 · grok", `-from`: the pill on `row` when a linked machine
    /// started its session for an outside agent there and it folds under
    /// nothing here, as under its holder's row, which says it ([`from_pill`]).
    pub(super) fn origin_pill(&self, row: &Row, cx: &App) -> Option<AnyElement> {
        if row.parent.is_some() {
            return None;
        }
        let origin = self.list.origin(row)?;
        let id = format!("{}-from", row.element_id);
        Some(from_pill(id, &origin, self.machines.read(cx), cx))
    }
}

/// "from node0 · grok": element `id`, the pill of a session that came from
/// `origin`: the machine that started it for an outside agent there, by its
/// icon and its name, as rho-ui reaches it or a link names it, then the MCP
/// server token the agent called with.
pub(crate) fn from_pill(id: String, origin: &Origin, machines: &Machines, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let machine = &origin.machine;
    let words = match &origin.via {
        Some(via) => format!("from {} · {via}", machines.label(machine)),
        None => format!("from {}", machines.label(machine)),
    };
    h_flex()
        .id(SharedString::from(id))
        .test_support()
        .aria_label(SharedString::from(words.clone()))
        .flex_shrink_0()
        .pill(theme)
        .border_1()
        .border_color(theme.border)
        .text_color(theme.muted_foreground)
        .child(Icon::new(machines.icon(machine)).with_size(pill::ICON))
        .child(words)
        .into_any_element()
}
