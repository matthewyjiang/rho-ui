//! Where a linked session runs and how its machine is reachable. A lead
//! card uses “on mac”; a flat inbox row uses the machine name alone.

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{ActiveTheme as _, Theme};
use gpui_kit::{
    div, rems, AnyElement, App, Div, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _,
};

use super::{SidebarView, LEAD_ICON, MACHINE_LABEL_REMS};
use crate::machine_icon::MachineIcon;
use crate::machines::{icon_tag, moon, KnownDaemons, MachineId, MachineTag, Machines, Presence};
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
                Presence::UnreachableSince(_) | Presence::NoRho => Some(Away::Unreachable),
                Presence::Online | Presence::Down(_) => None,
            }
        };
        let tag = MachineTag {
            label,
            icon: machines.icon(machine),
            asleep: away == Some(Away::Asleep),
        };
        Some(Elsewhere { tag, away })
    }

    /// The machine `row`'s session is on and how it is away, in words, with
    /// more than one machine.
    pub(super) fn machine_words(&self, row: &Row, cx: &App) -> Option<(MachineIcon, SharedString)> {
        if let Some(elsewhere) = self.elsewhere(row, cx) {
            return Some((elsewhere.tag.icon, elsewhere.spoken()));
        }
        let tag = Self::tag_of(self.machines.read(cx), &row.id.machine, cx)?;
        Some((tag.icon, tag.spoken()))
    }

    /// A row's machine, where it names one ([`Self::names_machine`]). A
    /// session another machine started also says how its own is away.
    pub(super) fn row_machine(&self, row: &Row, cx: &App) -> Option<AnyElement> {
        if !self.names_machine(row, cx) {
            return None;
        }
        let id = SharedString::from(format!("{}-machine", row.element_id));
        let Some(elsewhere) = self.elsewhere(row, cx) else {
            return self.place_machine(id, &row.id.machine, cx);
        };
        let spoken = elsewhere.spoken();
        let state = elsewhere.state();
        Some(
            elsewhere
                .tag
                .element(format!("{id}-tag").into(), None, cx.theme())
                .id(id)
                .test_support()
                .aria_label(spoken)
                .children(state.map(|state| div().flex_shrink_0().child(state)))
                .into_any_element(),
        )
    }

    /// Whether `row` names its machine: each does with more than one, or where
    /// another machine started it, but a bot's, whose chat's title bar does.
    pub(super) fn names_machine(&self, row: &Row, cx: &App) -> bool {
        row.bot.is_none() && self.machine_words(row, cx).is_some()
    }

    /// The moon on a bot's row while its machine is asleep, which its row
    /// doesn't name.
    pub(super) fn bot_moon(&self, row: &Row, cx: &App) -> Option<AnyElement> {
        row.bot?;
        let tag = Self::tag_of(self.machines.read(cx), &row.id.machine, cx)?;
        let moon = tag.asleep.then(|| moon(cx.theme()))?;
        let id = SharedString::from(format!("{}-asleep", row.element_id));
        let moon = div().id(id).test_support().flex_shrink_0().child(moon);
        Some(moon.into_any_element())
    }

    /// [`Self::tag_of`] `machine` as element `id`.
    pub(super) fn place_machine(
        &self,
        id: SharedString,
        machine: &MachineId,
        cx: &App,
    ) -> Option<AnyElement> {
        let tag = Self::tag_of(self.machines.read(cx), machine, cx)?;
        let tag = tag.element(id, Some(rems(MACHINE_LABEL_REMS)), cx.theme());
        Some(tag.into_any_element())
    }

    /// "from Ship the parser", `-from`: the tag on a search's match, which
    /// says the lead it is under.
    pub(super) fn left_out_tag(&self, row: &Row, cx: &App) -> Option<AnyElement> {
        let lead = self.list.lead_left_out(&row.id)?;
        let id = format!("{}-from", row.element_id).into();
        let label = SharedString::from(format!("from {}", lead.display_title()));
        let tag = icon_tag(id, LEAD_ICON, label.clone(), label, None, cx.theme());
        Some(tag.into_any_element())
    }
}

/// "from node0 · grok": where a session `origin` started came from, the
/// machine that started it for an outside agent there, by the name its
/// daemon gave itself, else the settings' name for it unless it is this
/// machine, else a link's, then the MCP server token the agent called with.
pub(super) fn origin_label(origin: &Origin, machines: &Machines) -> String {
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
    match &origin.via {
        Some(via) => format!("from {name} · {via}"),
        None => format!("from {name}"),
    }
}

/// [`origin_label`] as element `id`, with the machine's icon.
pub(crate) fn origin_tag(
    id: SharedString,
    origin: &Origin,
    machines: &Machines,
    theme: &Theme,
) -> Div {
    let tag = MachineTag {
        label: origin_label(origin, machines).into(),
        icon: machines.icon(&origin.machine),
        asleep: false,
    };
    tag.element(id, None, theme)
}
