//! What a row says of a machine rho-ui can't reach: a moon after the
//! machine's name while it is asleep, and on a session another machine's
//! session started, a machine tag on its line naming the machine it runs
//! on ("on mac"), with its moon, "unreachable", or "detached" once the two
//! machines were unlinked. A session an outside agent of a linked machine
//! started says the same under its holder's row, on a line of its own;
//! folded under nothing, where it came from ("from node0 · grok"), as its
//! session header does.

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{ActiveTheme as _, Theme};
use gpui_kit::{
    div, rems, AnyElement, App, Div, InteractiveElement as _, IntoElement, ParentElement as _,
    Rems, SharedString, StatefulInteractiveElement as _, Styled as _,
};

use super::{SidebarView, MACHINE_LABEL_REMS};
use crate::machines::{KnownDaemons, MachineId, MachineTag, Machines, Presence};
use crate::session_list::{Origin, Row};

/// Whether machine `id` is there, as its mark says.
pub(super) fn presence(machines: &Machines, id: &MachineId, cx: &App) -> Presence {
    machines.presence(id, KnownDaemons::of(id, cx).as_ref())
}

/// The machine a row's session runs on, when that is another than its
/// starter's, and how it is away, if it is.
struct Elsewhere {
    /// "on mac", with its icon, and a moon while the machine is asleep.
    tag: MachineTag,
    away: Option<Away>,
}

/// How the machine a row's session runs on is away.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Away {
    Asleep,
    Unreachable,
    /// The starting machine hears no more of it, once the two were
    /// unlinked.
    Detached,
}

impl Away {
    fn word(self) -> &'static str {
        match self {
            Away::Asleep => "asleep",
            Away::Unreachable => "unreachable",
            Away::Detached => "detached",
        }
    }
}

impl Elsewhere {
    /// What assistive technology reads of it: "on mac", with how it is
    /// away.
    fn spoken(&self) -> SharedString {
        match self.away {
            Some(away) => format!("{}, {}", self.tag.label, away.word()).into(),
            None => self.tag.label.clone(),
        }
    }

    /// How it is away in words after it, "· unreachable", where the tag's
    /// moon doesn't say it.
    fn state(&self) -> Option<String> {
        let away = self.away.filter(|away| *away != Away::Asleep)?;
        Some(format!("· {}", away.word()))
    }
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
        let detached = row
            .heard
            .as_ref()
            .is_some_and(|heard| heard.detached_since.is_some());
        let away = if detached {
            Some(Away::Detached)
        } else {
            match presence(machines, machine, cx) {
                Presence::Asleep(_) => Some(Away::Asleep),
                Presence::UnreachableSince(_) => Some(Away::Unreachable),
                Presence::Online | Presence::Down(_) => None,
            }
        };
        let tag = MachineTag {
            label: format!("on {label}").into(),
            icon: machines.icon(machine),
            asleep: away == Some(Away::Asleep),
        };
        Some(Elsewhere { tag, away })
    }

    /// "on mac", `-machine`: the machine tag on `row` when its session
    /// runs on another machine than the session that started it, on its
    /// line, cut past the cap a row's own machine tag has, which counts
    /// "on " here.
    pub(super) fn machine_tag(&self, row: &Row, cx: &App) -> Option<AnyElement> {
        self.elsewhere_tag(row, Some(rems(MACHINE_LABEL_REMS)), cx)
    }

    /// "on mac", `-machine`: the machine tag of `row`, a session under a
    /// holder's row, on a line of its own, which it gives way to.
    pub(super) fn held_tag(&self, row: &Row, cx: &App) -> Option<AnyElement> {
        self.elsewhere_tag(row, None, cx)
    }

    /// The machine `row`'s session runs on ([`Self::elsewhere`]) in a
    /// machine tag, its label cut past `cap` ([`MachineTag::element`]),
    /// then how that machine is away, if it is: a moon, "unreachable", or
    /// "detached", which the label giving way never cuts.
    fn elsewhere_tag(&self, row: &Row, cap: Option<Rems>, cx: &App) -> Option<AnyElement> {
        let elsewhere = self.elsewhere(row, cx)?;
        let id = SharedString::from(format!("{}-machine", row.element_id));
        let spoken = elsewhere.spoken();
        let state = elsewhere.state();
        Some(
            elsewhere
                .tag
                .element(format!("{id}-tag").into(), cap, cx.theme())
                .id(id)
                .test_support()
                .aria_label(spoken)
                .children(state.map(|state| div().flex_shrink_0().child(state)))
                .into_any_element(),
        )
    }

    /// "from node0 · grok", `-from`: the tag on `row` when a linked machine
    /// started its session for an outside agent there and it folds under
    /// nothing here, as under its holder's row, which says it
    /// ([`origin_tag`]).
    pub(super) fn row_origin_tag(&self, row: &Row, cx: &App) -> Option<AnyElement> {
        if row.parent.is_some() {
            return None;
        }
        let origin = self.list.origin(row)?;
        let id = format!("{}-from", row.element_id).into();
        Some(origin_tag(id, &origin, self.machines.read(cx), cx.theme()).into_any_element())
    }
}

/// "from node0 · grok": element `id`, the machine tag of a session that came
/// from `origin`: the machine that started it for an outside agent there, by
/// its icon and the name its daemon gave itself, else the settings' name
/// for it unless it is this machine, else a link's, then the MCP server
/// token the agent called with.
pub(crate) fn origin_tag(
    id: SharedString,
    origin: &Origin,
    machines: &Machines,
    theme: &Theme,
) -> Div {
    let machine = &origin.machine;
    let name = origin
        .name
        .as_deref()
        .map(SharedString::from)
        .or_else(|| machines.name(machine).filter(|_| !machine.is_local()))
        // One rho-ui reaches by no daemon of its own (`machine` is then
        // this machine, or one gone from the settings), as a link names it.
        .or_else(|| machines.name(&MachineId::linked(&origin.daemon)))
        .unwrap_or_else(|| "another machine".into());
    let label = match &origin.via {
        Some(via) => format!("from {name} · {via}"),
        None => format!("from {name}"),
    };
    let tag = MachineTag {
        label: label.into(),
        icon: machines.icon(machine),
        asleep: false,
    };
    tag.element(id, None, theme)
}
