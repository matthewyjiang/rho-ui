//! What a row says of a machine rho-ui can't reach: a moon after the
//! machine's name while it is asleep, and on a session another machine's
//! session started, a pill naming the machine it runs on ("on mac"), with
//! its moon, "unreachable", or "detached" once the two machines were
//! unlinked. A session an outside agent of a linked machine started says
//! it in a machine tag instead, as rows say their own machine: under its
//! holder's row, on a line of its own; folded under nothing, where it came
//! from ("from node0 · grok"), as its session header does.

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{h_flex, ActiveTheme as _, Icon, Sizable as _};
use gpui_kit::{
    AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _,
};

use super::{machine_tag, SidebarView};
use crate::design::{pill, Pill as _};
use crate::machine_icon::MachineIcon;
use crate::machines::{moon, KnownDaemons, MachineId, MachineTag, Machines, Presence};
use crate::session_list::{Origin, Row};

/// Whether machine `id` is there, as its mark says.
pub(super) fn presence(machines: &Machines, id: &MachineId, cx: &App) -> Presence {
    machines.presence(id, KnownDaemons::of(id, cx).as_ref())
}

/// The machine a row's session runs on, when that is another than its
/// starter's, and how it is away, if it is.
struct Elsewhere {
    /// "on mac".
    words: String,
    icon: MachineIcon,
    /// Asleep, and not detached.
    asleep: bool,
    /// "unreachable", or "detached" once the starting machine hears no
    /// more of it.
    state: Option<&'static str>,
}

impl SidebarView {
    /// Machine `id`'s tag beside a row on it, with more than one machine,
    /// marked asleep while it is.
    pub(super) fn tag_of(machines: &Machines, id: &MachineId, cx: &App) -> Option<MachineTag> {
        let tag = machines.tag(id)?;
        let asleep = matches!(presence(machines, id, cx), Presence::Asleep(_));
        Some(MachineTag { asleep, ..tag })
    }

    /// Where `row` runs, when its session runs on another machine than the
    /// session or holder that started it. A machine neither the settings
    /// nor a link names, as once the two were unlinked, is named as the
    /// starting machine last heard.
    fn elsewhere(&self, row: &Row, cx: &App) -> Option<Elsewhere> {
        let parent = row.parent.as_ref()?;
        let machine = &row.id.machine;
        if parent.id.machine == *machine {
            return None;
        }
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
        let state = if detached {
            Some("detached")
        } else {
            match presence {
                Presence::UnreachableSince(_) => Some("unreachable"),
                Presence::Asleep(_) | Presence::Online | Presence::Down(_) => None,
            }
        };
        Some(Elsewhere {
            words: format!("on {label}"),
            icon: machines.icon(machine),
            asleep: matches!(presence, Presence::Asleep(_)) && !detached,
            state,
        })
    }

    /// "on mac": the pill on `row` when its session runs on another machine
    /// than the session that started it ([`Self::elsewhere`]), with the
    /// machine's icon, then how it is away, if it is: a moon,
    /// "unreachable", or "detached".
    pub(super) fn machine_pill(&self, row: &Row, cx: &App) -> Option<AnyElement> {
        let Elsewhere {
            words,
            icon,
            asleep,
            state,
        } = self.elsewhere(row, cx)?;
        let theme = cx.theme();
        let aria = match (state, asleep) {
            (Some(state), _) => format!("{words}, {state}"),
            (None, true) => format!("{words}, asleep"),
            (None, false) => words.clone(),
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
                .child(Icon::new(icon).with_size(pill::ICON))
                .child(words)
                .children(asleep.then(|| moon(theme)))
                .children(state.map(|state| format!("· {state}")))
                .into_any_element(),
        )
    }

    /// "on mac", `-machine`: the machine tag of `row`, a session under a
    /// holder's row, on the machine it runs on ([`Self::elsewhere`]), with
    /// how that is away.
    pub(super) fn held_tag(&self, row: &Row, cx: &App) -> Option<AnyElement> {
        let Elsewhere {
            words,
            icon,
            asleep,
            state,
        } = self.elsewhere(row, cx)?;
        let label = match state {
            Some(state) => format!("{words} · {state}"),
            None => words,
        };
        let tag = MachineTag {
            label: label.into(),
            icon,
            asleep,
        };
        let id = SharedString::from(format!("{}-machine", row.element_id));
        Some(machine_tag(id, tag, None, cx.theme()).into_any_element())
    }

    /// "from node0 · grok", `-from`: the tag on `row` when a linked machine
    /// started its session for an outside agent there and it folds under
    /// nothing here, as under its holder's row, which says it
    /// ([`origin_tag`]).
    pub(super) fn origin_tag(&self, row: &Row, cx: &App) -> Option<AnyElement> {
        if row.parent.is_some() {
            return None;
        }
        let origin = self.list.origin(row)?;
        let id = format!("{}-from", row.element_id);
        Some(origin_tag(id, &origin, self.machines.read(cx), cx))
    }
}

/// "from node0 · grok": element `id`, the machine tag of a session that came
/// from `origin`: the machine that started it for an outside agent there, by
/// its icon and the name its daemon gave itself, else the name a link gives
/// it, then the MCP server token the agent called with.
pub(crate) fn origin_tag(id: String, origin: &Origin, machines: &Machines, cx: &App) -> AnyElement {
    let name = origin
        .name
        .as_deref()
        .map(SharedString::from)
        .or_else(|| machines.name(&MachineId::linked(&origin.daemon)))
        .unwrap_or_else(|| "another machine".into());
    let label = match &origin.via {
        Some(via) => format!("from {name} · {via}"),
        None => format!("from {name}"),
    };
    let tag = MachineTag {
        label: label.into(),
        icon: machines.icon(&origin.machine),
        asleep: false,
    };
    machine_tag(id.into(), tag, None, cx.theme()).into_any_element()
}
