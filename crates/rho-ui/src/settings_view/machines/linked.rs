//! The same one-hop choices in Add machine, the graph and the list.

use std::collections::{BTreeMap, HashMap};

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

use super::{is_bridge, join, rows::section, Inspected, SettingsView};
use crate::confirm::{Confirmation, Stakes};
use crate::keys::in_page;
use crate::machines::{MachineId, ViaJoin};

pub(super) struct Peer {
    pub(super) via: MachineId,
    pub(super) link: MachineLink,
    step: Option<JoinStep>,
}

impl SettingsView {
    /// The graph collapses duplicate connections. For adding, ssh and a
    /// paired device can have different rights even on the same machine.
    pub(super) fn peers(&self, cx: &App) -> Vec<Peer> {
        let machines = self.machine_list.read(cx);
        let known = crate::machines::KnownDaemons::all(cx);
        let mut best = HashMap::new();
        let mut peers = Vec::new();
        for via in super::links::machine_ids(cx) {
            let Some(daemon) = self.machines.links.daemon(&via, cx) else {
                continue;
            };
            for link in machines.live_links(&via) {
                if known.iter().any(|(_, id)| *id == link.machine) {
                    continue;
                }
                let step = match machines.join_through(&via) {
                    Some(ViaJoin::Running(join, _)) if !in_page(cx) => join
                        .rows()
                        .iter()
                        .find(|row| row.machine.id == link.machine && row.step != JoinStep::Added)
                        .map(|row| row.step.clone()),
                    _ => None,
                };
                let active = matches!(step, Some(JoinStep::Pending | JoinStep::Adding));
                let rank = (
                    !active,
                    !daemon.info().joins_once(),
                    link.vouch_accepted == Some(false),
                    !matches!(link.state, LinkState::Online { .. }),
                    step.is_some(),
                    is_bridge(&via, cx),
                );
                let peer = Peer {
                    via: via.clone(),
                    link,
                    step,
                };
                match best.entry(peer.link.machine.clone()) {
                    std::collections::hash_map::Entry::Vacant(entry) => {
                        entry.insert((rank, peers.len()));
                        peers.push(peer);
                    }
                    std::collections::hash_map::Entry::Occupied(mut entry) => {
                        let (old, index) = entry.get_mut();
                        if rank < *old {
                            *old = rank;
                            peers[*index] = peer;
                        }
                    }
                }
            }
        }
        peers
    }

    pub(super) fn linked_sections(
        &self,
        only: Option<&DaemonId>,
        cx: &mut Context<'_, Self>,
    ) -> Vec<AnyElement> {
        let view = cx.entity().downgrade();
        let peers: Vec<_> = self
            .peers(cx)
            .into_iter()
            .filter(|peer| only.is_none_or(|id| peer.link.machine == *id))
            .collect();
        if peers.is_empty() {
            if let Some(id) = only {
                if let Some((_, name)) = self.mesh(cx).peers.iter().find(|(peer, _)| peer == id) {
                    let mut rows = vec![div().text_sm().child("Unlinked").into_any_element()];
                    if !in_page(cx) {
                        rows.push(
                            h_flex()
                                .child(
                                    Button::new("peer-pair")
                                        .outline()
                                        .small()
                                        .label("Use pairing code")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.pair_bridge_machine(window, cx);
                                        })),
                                )
                                .into_any_element(),
                        );
                    }
                    return vec![section("unlinked-peer", Some(name.clone().into()), rows)
                        .into_any_element()];
                }
            }
            return Vec::new();
        }
        let mut rows = Vec::new();
        if !in_page(cx) {
            let all: Vec<_> = peers
                .iter()
                .filter(|peer| peer.step.is_none())
                .map(Peer::selection)
                .collect();
            if all.len() > 1 {
                rows.push(
                    h_flex()
                        .child(add_button("add-all-linked".to_owned(), all, &view))
                        .into_any_element(),
                );
            }
        }
        for peer in peers {
            let row = if let Some(step) = &peer.step {
                let row = rho_ui_core::JoinRow {
                    machine: peer.identity(),
                    step: step.clone(),
                };
                join::machine_row(
                    &peer.via,
                    self.machine_list.read(cx),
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
        let mut sections = vec![
            section("linked-machines", Some("Linked machines".into()), rows).into_any_element(),
        ];
        if in_page(cx) {
            sections.push(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child("Add linked machines in the desktop app, or over SSH here.")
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

    fn selection(&self) -> (MachineId, DaemonIdentity) {
        (self.via.clone(), self.identity())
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
            Some(add_button(id, vec![self.selection()], view))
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
    selected: Vec<(MachineId, DaemonIdentity)>,
    view: &WeakEntity<SettingsView>,
) -> Button {
    let (label, subject) = match selected.as_slice() {
        [(_, one)] => ("Add…", one.name.clone()),
        many => ("Add all…", format!("{} machines", many.len())),
    };
    let view = view.clone();
    Button::new(SharedString::from(id))
        .outline()
        .small()
        .label(label)
        .accessibility_label(format!("Add {subject}"))
        .on_click(move |_, window, cx| {
            let names = selected
                .iter()
                .map(|(_, peer)| peer.name.as_str())
                .collect::<Vec<_>>();
            let names = match names.as_slice() {
                [first @ .., last] if !first.is_empty() => {
                    format!("{} and {last}", first.join(", "))
                }
                _ => names.join(""),
            };
            let view = view.clone();
            let mut routes = BTreeMap::<MachineId, Vec<DaemonIdentity>>::new();
            for (via, machine) in &selected {
                routes.entry(via.clone()).or_default().push(machine.clone());
            }
            Confirmation {
                icon: Lucide::Server,
                stakes: Stakes::Change,
                title: format!("Add {subject}?").into(),
                consequence: format!("Rho UI gets full access to {names}.").into(),
                confirm: "Add".into(),
            }
            .ask(window, cx, move |_, cx| {
                let _ = view.update(cx, |this, cx| {
                    for (via, selected) in routes {
                        if let Some(daemon) = this.machines.links.daemon(&via, cx) {
                            this.machine_list.update(cx, |machines, cx| {
                                machines.add_linked(&via, selected, &daemon, cx);
                            });
                        }
                    }
                    this.inspect(Some(Inspected::AddMachine), cx);
                });
            });
        })
}
