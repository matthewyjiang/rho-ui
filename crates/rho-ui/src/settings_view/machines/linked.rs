//! The same one-hop choices in Add machine, the graph and the list.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex, ActiveTheme as _, Sizable as _,
};
use gpui_kit::{
    div, AnyElement, App, Context, IntoElement as _, ParentElement as _, SharedString, Styled as _,
    WeakEntity,
};
use rho_ui_core::{DaemonId, DaemonIdentity, JoinStep, LinkState, MachineLink};

use super::graph::Item;
use super::links::Mesh;
use super::{is_bridge, join, list, rows::section, Inspected, SettingsView};
use crate::confirm::{Confirmation, Stakes};
use crate::keys::in_page;
use crate::machines::{MachineId, ViaJoin};
use crate::web_gaps::Gap;

pub(super) struct Peer {
    pub(super) via: MachineId,
    pub(super) link: MachineLink,
    step: Option<JoinStep>,
}

impl SettingsView {
    /// Keep a join on the route the person chose. Otherwise prefer a live,
    /// accepting link through this machine or ssh over a paired device.
    pub(super) fn peers(&self, cx: &App) -> Vec<Peer> {
        let mesh = self.mesh(cx);
        mesh.peers
            .iter()
            .filter_map(|(id, _)| self.peer(&mesh, id, cx))
            .collect()
    }

    fn peer(&self, mesh: &Mesh, id: &DaemonId, cx: &App) -> Option<Peer> {
        let machines = self.machine_list.read(cx);
        mesh.links_of(&Item::Peer(id.clone()))
            .filter_map(|(link, _)| link.reached())
            .filter(|half| !matches!(half.link.state, LinkState::Unlinked { .. }))
            .map(|half| {
                let via = &half.keeper;
                let step = match machines.join_through(via) {
                    Some(ViaJoin::Running(join)) => join
                        .rows()
                        .iter()
                        .find(|row| row.machine.id == *id && row.step != JoinStep::Added)
                        .map(|row| row.step.clone()),
                    _ => None,
                };
                let supported = self
                    .machines
                    .links
                    .daemon(via, cx)
                    .is_some_and(|daemon| daemon.info().joins_once());
                let rank = (
                    step.is_none(),
                    !supported,
                    half.link.vouch_accepted == Some(false),
                    !matches!(half.link.state, LinkState::Online { .. }),
                    is_bridge(via, cx),
                );
                (
                    rank,
                    Peer {
                        via: via.clone(),
                        link: half.link.clone(),
                        step: step.filter(|_| !in_page(cx)),
                    },
                )
            })
            .min_by_key(|(rank, _)| *rank)
            .map(|(_, peer)| peer)
    }

    pub(super) fn linked_sections(
        &self,
        only: Option<&DaemonId>,
        cx: &mut Context<'_, Self>,
    ) -> Vec<AnyElement> {
        let view = cx.entity().downgrade();
        let peers = self.peers(cx);
        let mut sections = Vec::new();
        for via in super::links::machine_ids(cx) {
            let group: Vec<_> = peers
                .iter()
                .filter(|peer| peer.via == via && only.is_none_or(|id| peer.link.machine == *id))
                .collect();
            if group.is_empty() {
                continue;
            }
            let title = format!("Linked with {}", list::spoken_label(&via, cx));
            let mut rows = Vec::new();
            if !in_page(cx) {
                let all: Vec<_> = group
                    .iter()
                    .filter(|peer| peer.step.is_none())
                    .map(|peer| peer.identity())
                    .collect();
                if all.len() > 1 {
                    let button = add_button(format!("add-all-{via}"), &via, all, &view);
                    rows.push(h_flex().child(button).into_any_element());
                }
            }
            for peer in group {
                let row = if let Some(step) = &peer.step {
                    let row = rho_ui_core::JoinRow {
                        machine: peer.identity(),
                        step: step.clone(),
                    };
                    join::machine_row(
                        &via,
                        &list::label(&via, cx),
                        &row,
                        Some(&peer.link),
                        &view,
                        cx,
                    )
                } else {
                    let id = if only.is_some() {
                        "peer-add".to_owned()
                    } else {
                        format!("add-linked-{}", peer.link.machine)
                    };
                    peer.row(id, &view, cx)
                };
                rows.push(row);
            }
            sections.push(
                section(format!("linked-{via}"), Some(title.into()), rows).into_any_element(),
            );
        }
        if !sections.is_empty() && in_page(cx) {
            sections.push(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(Gap::Bridge.why())
                    .into_any_element(),
            );
        }
        sections
    }
}

impl Peer {
    fn identity(&self) -> DaemonIdentity {
        DaemonIdentity::new(self.link.machine.clone(), self.link.name.clone())
    }

    pub(super) fn row(&self, id: String, view: &WeakEntity<SettingsView>, cx: &App) -> AnyElement {
        let name = self.link.name.clone();
        let action = if in_page(cx) {
            None
        } else if self.step.is_some() {
            let peer = self.link.machine.clone();
            let view = view.clone();
            Some(
                Button::new(SharedString::from(id))
                    .small()
                    .ghost()
                    .label("Details")
                    .accessibility_label(format!("Details for {name}"))
                    .on_click(move |_, _, cx| {
                        let _ = view.update(cx, |this, cx| {
                            this.inspect(Some(Inspected::Peer(peer.clone())), cx);
                        });
                    }),
            )
        } else {
            Some(add_button(id, &self.via, vec![self.identity()], view))
        };
        h_flex()
            .w_full()
            .gap_2()
            .child(div().flex_1().min_w_0().truncate().text_sm().child(name))
            .children(action)
            .into_any_element()
    }
}

fn add_button(
    id: String,
    via: &MachineId,
    selected: Vec<DaemonIdentity>,
    view: &WeakEntity<SettingsView>,
) -> Button {
    let (label, subject) = match selected.as_slice() {
        [one] => ("Add…", one.name.clone()),
        many => ("Add all…", format!("{} machines", many.len())),
    };
    let (view, via) = (view.clone(), via.clone());
    Button::new(SharedString::from(id))
        .outline()
        .small()
        .label(label)
        .accessibility_label(format!("Add {subject}"))
        .on_click(move |_, window, cx| {
            let names = selected
                .iter()
                .map(|peer| peer.name.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            let (view, via, selected) = (view.clone(), via.clone(), selected.clone());
            Confirmation {
                icon: Lucide::Server,
                stakes: Stakes::Change,
                title: format!("Add {subject} to Rho UI?").into(),
                consequence: format!("Rho UI will have full control of {names}.").into(),
                confirm: "Add".into(),
            }
            .ask(window, cx, move |_, cx| {
                let _ = view.update(cx, |this, cx| {
                    let Some(daemon) = this.machines.links.daemon(&via, cx) else {
                        return;
                    };
                    this.machine_list.update(cx, |machines, cx| {
                        machines.add_linked(&via, selected, &daemon, cx);
                    });
                    this.inspect(Some(Inspected::AddMachine), cx);
                });
            });
        })
}
