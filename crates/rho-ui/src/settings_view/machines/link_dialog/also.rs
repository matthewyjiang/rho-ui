//! Machine join (rho 3.19): linking a machine with no links yet with one
//! that has some offers to link it with each of those too, through the
//! one (`rho/mesh/link_all`). Each machine is ticked but one on an older
//! Rho or that takes no vouched machine, listed so it shows why. Once Link
//! is done, [`Setups::link_rest`] links the ticked ones, each in full or
//! not at all, and says what came of each.

use std::collections::HashSet;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{checkbox::Checkbox, h_flex, v_flex, ActiveTheme as _, Disableable as _};
use gpui_kit::{
    div, AnyElement, App, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    SharedString, Styled as _,
};
use rho_ui_core::{Daemon, DaemonId, Grant, LinkState};

use super::LinkDialog;
use crate::machines::{KnownDaemons, MachineId, Peer, Setups, Via};
use crate::settings_view::machines::link_inspector::grant_words;
use crate::settings_view::machines::{list, SettingsView};
use crate::updates::UpdateRho;
use crate::words::{following, listed};

/// What the person unticked of "Also link": all of it, or some machines.
#[derive(Clone, Debug, Default)]
pub(super) struct Unticked {
    all: bool,
    machines: HashSet<DaemonId>,
}

/// One machine a join may link the newcomer with.
struct Other {
    id: DaemonId,
    name: SharedString,
    can: Can,
    /// Which machine of Rho UI's it is, if one.
    machine: Option<MachineId>,
}

/// Whether a join can link the newcomer with a machine, as the machine
/// vouching last heard from it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Can {
    /// It takes vouched machines, or hasn't said since the vouching
    /// machine started: it's asked once it is online.
    Link,
    /// Online, and never said whether it takes vouches, as a Rho before
    /// 3.19 never does.
    OlderRho,
    /// A person there turned vouches off, or lowered what the vouching
    /// machine may do there.
    Refuses,
}

impl Can {
    fn of(link: &rho_ui_core::MachineLink) -> Self {
        match (link.vouch_accepted, &link.state) {
            (Some(false), _) => Self::Refuses,
            (None, LinkState::Online { .. }) => Self::OlderRho,
            (Some(true) | None, _) => Self::Link,
        }
    }
}

/// Linking `newcomer`, with no links yet, with what `via` is linked with.
pub(super) struct Join {
    newcomer: MachineId,
    newcomer_id: DaemonId,
    via: (MachineId, DaemonId),
    others: Vec<Other>,
}

impl Join {
    /// Linking `from` with `to` as a join: one has no link yet, the other
    /// has some, and both Rhos join once; `None` otherwise.
    pub(super) fn of(
        view: &SettingsView,
        from: &MachineId,
        to: &MachineId,
        cx: &App,
    ) -> Option<Self> {
        let machines = view.machine_list.read(cx);
        let linked = |machine: &MachineId| machines.live_links(machine);
        let (newcomer, via, others) = match (linked(from), linked(to)) {
            (none, others) if none.is_empty() && !others.is_empty() => (from, to, others),
            (others, none) if none.is_empty() && !others.is_empty() => (to, from, others),
            _ => return None,
        };
        let links = &view.machines.links;
        let newcomer_daemon = links.daemon(newcomer, cx)?;
        let joins = |daemon: &Daemon| daemon.info().joins_once();
        if !joins(&newcomer_daemon) || !links.daemon(via, cx).is_some_and(|via| joins(&via)) {
            return None;
        }
        let newcomer_id = newcomer_daemon.info().identity()?.id.clone();
        let known = KnownDaemons::all(cx);
        let others: Vec<Other> = others
            .into_iter()
            .filter(|link| link.machine != newcomer_id)
            .map(|link| Other {
                can: Can::of(&link),
                machine: known
                    .iter()
                    .find(|(_, daemon)| *daemon == link.machine)
                    .map(|(machine, _)| machine.clone()),
                id: link.machine,
                name: link.name.into(),
            })
            .collect();
        if others.is_empty() {
            return None;
        }
        Some(Self {
            newcomer: newcomer.clone(),
            newcomer_id,
            via: (via.clone(), KnownDaemons::of(via, cx)?),
            others,
        })
    }

    /// Once the link is made, has [`Setups`] link the newcomer with each
    /// machine `unticked` leaves; nothing with none.
    pub(super) fn start(self, unticked: &Unticked, cx: &mut App) {
        if unticked.all {
            return;
        }
        let peers: Vec<Peer> = (self.others.into_iter())
            .filter(|other| other.can == Can::Link && !unticked.machines.contains(&other.id))
            .map(|other| Peer::waiting(other.id, other.name.to_string()))
            .collect();
        if peers.is_empty() {
            return;
        }
        let (machine, daemon) = self.via;
        let via = Via { machine, daemon };
        if let Some(setups) = Setups::shared(cx) {
            setups.update(cx, |setups, cx| {
                setups.link_rest(&self.newcomer, self.newcomer_id, via, peers, cx);
            });
        }
    }

    /// The option and a row for each machine, ticked as `unticked` says.
    pub(super) fn render(
        &self,
        unticked: &Unticked,
        cx: &mut Context<'_, LinkDialog>,
    ) -> AnyElement {
        let theme = cx.theme();
        let (muted, border) = (theme.muted_foreground, theme.border);
        let newcomer = list::label(&self.newcomer, cx);
        let able: Vec<SharedString> = self
            .others
            .iter()
            .filter(|other| other.can == Can::Link)
            .map(|other| other.name.clone())
            .collect();
        let access = access();
        let rows: Vec<AnyElement> = self
            .others
            .iter()
            .map(|other| {
                let can = other.can == Can::Link;
                let ticked = can && !unticked.all && !unticked.machines.contains(&other.id);
                let under = match other.can {
                    Can::Link => access.clone(),
                    Can::OlderRho if other.machine.is_none() => {
                        format!("Run rho update on {} first", other.name)
                    }
                    Can::OlderRho => format!("Update Rho on {} first", other.name),
                    Can::Refuses => {
                        format!("Takes no vouched machine: link it with {newcomer} directly")
                    }
                };
                let id = other.id.clone();
                let update = (other.machine.as_ref())
                    .filter(|_| other.can == Can::OlderRho)
                    .map(|machine| UpdateRho::new(&format!("link-also-{}", other.name), machine));
                let checkbox =
                    Checkbox::new(SharedString::from(format!("link-also-{}", other.name)))
                        .label(other.name.clone())
                        .checked(ticked)
                        .disabled(!can || unticked.all)
                        .child(div().text_xs().text_color(muted).child(under))
                        .on_click(cx.listener(move |this, ticked: &bool, _, cx| {
                            if *ticked {
                                this.unticked.machines.remove(&id);
                            } else {
                                this.unticked.machines.insert(id.clone());
                            }
                            cx.notify();
                        }));
                h_flex()
                    .justify_between()
                    .gap_3()
                    .child(div().flex_1().min_w_0().child(checkbox))
                    .children(update)
                    .into_any_element()
            })
            .collect();
        v_flex()
            .id("link-also")
            .test_support()
            .gap_3()
            .pt_4()
            .border_t_1()
            .border_color(border)
            .child(
                Checkbox::new("link-also-all")
                    .label(format!("Also link {newcomer} with {}", listed(&able)))
                    .checked(!unticked.all && !able.is_empty())
                    .disabled(able.is_empty())
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted)
                            .child("Each link is its own, with the same access both ways:"),
                    )
                    .on_click(cx.listener(|this, ticked: &bool, _, cx| {
                        this.unticked.all = !*ticked;
                        cx.notify();
                    })),
            )
            .child(v_flex().pl_6().gap_3().children(rows))
            .into_any_element()
    }
}

/// What a link a join makes allows each way, by default: "up to Bypass,
/// any folder · change after linking".
fn access() -> String {
    let [_, up_to, folders] = grant_words(&Grant::default());
    format!(
        "{}, {} · change after linking",
        following(&up_to),
        following(&folders)
    )
}
