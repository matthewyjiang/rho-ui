//! A link in the inspector: the two machines and how the link between them
//! is doing, then what each may do on the other, side by side, then
//! Unlink.
//!
//! Each column is named for the machine that keeps and enforces it: "On
//! mac" says what the other machine's agents may do on mac. Rho UI changes
//! a grant on the machine that keeps it, so a column is read-only while
//! Rho UI doesn't reach that machine, showing the grant as the machine last
//! reported it. Each control changes its part of the grant alone: a change
//! shows at once and goes after any still on its way
//! ([`crate::machines::Machines::change_grant`]); a failed one says why
//! under both columns until a later change to that grant lands. A mode a
//! newer Rho names is read-only, in its picker alone where the keeper's Rho
//! changes only the parts named, else in the whole column.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Enter, Input, InputEvent, InputState},
    popover::Popover,
    select::{Select, SelectEvent, SelectState},
    switch::Switch,
    tag::Tag,
    v_flex, ActiveTheme as _, Disableable as _, Icon, IndexPath, Sizable as _,
};
use gpui_kit::{
    div, Anchor, AnyElement, App, AppContext as _, Context, Entity, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, WeakEntity, Window,
};
use rho_ui_core::{DaemonId, Folders, Grant, GrantChange, LinkState, PermissionMode};

use super::graph::{chip_words, clock, item_label, Item};
use super::links::{Kept, Linked, Mesh, MODES};
use super::list;
use super::rows::{section, Row};
use super::{SettingsView, HIDE_ROOM};
use crate::confirm::{Confirmation, Stakes};
use crate::design::space;
use crate::machines::{MachineId, Presence};
use crate::settings::Settings;
use crate::updates::UpdateRho;

/// The retained parts of the link inspector: each editable column's, by
/// the machine that keeps the grant, for the link shown.
pub(super) type GrantPickers = HashMap<MachineId, GrantPicker>;

/// The mode picker of one machine's grant, and the folder being typed for
/// its Add folder.
pub(super) struct GrantPicker {
    /// The mode the picker shows.
    shown: Option<PermissionMode>,
    mode: Entity<SelectState<Vec<SharedString>>>,
    folder: Entity<InputState>,
    _subscriptions: [Subscription; 2],
}

/// What a grant says in words, one row each, for the link preview and a
/// read-only column: who may do what, up to which mode, in which folders.
pub(super) fn grant_words(grant: &Grant) -> [String; 3] {
    let may = if grant.sessions {
        "Start and talk to sessions"
    } else {
        "Only see sessions"
    };
    let up_to = grant
        .up_to
        .map_or("a mode Rho UI doesn't know", PermissionMode::label);
    let folders = match &grant.folders {
        Folders::Any => "Any folder".to_owned(),
        Folders::Only(folders) if folders.is_empty() => "No folder".to_owned(),
        Folders::Only(folders) => folders
            .iter()
            .map(|folder| folder.display().to_string())
            .collect::<Vec<_>>()
            .join(", "),
    };
    [may.to_owned(), format!("Up to {up_to}"), folders]
}

pub(super) fn endpoint_labels(link: &Linked, mesh: &Mesh, cx: &App) -> [SharedString; 2] {
    link.ends.each_ref().map(|end| match end {
        Item::Machine(id) => list::spoken_label(id, cx).into(),
        _ => item_label(end, mesh, cx),
    })
}

impl SettingsView {
    /// Gives each machine whose grant the inspector shows editable its
    /// [`GrantPicker`], and drops the rest, as the link `ends` join.
    pub(super) fn sync_grant_pickers(
        &mut self,
        ends: &[Item; 2],
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let mesh = self.mesh(cx);
        let kept: Vec<(MachineId, Grant)> =
            mesh.between(&ends[0], &ends[1])
                .map_or_else(Vec::new, |link| {
                    (0..2)
                        .filter_map(|index| match link.kept(index) {
                            Kept::Here { keeper, grant, .. } => Some((keeper, grant)),
                            Kept::Newer(_) | Kept::Reported(_) => None,
                        })
                        .collect()
                });
        let pickers = &mut self.machines.pickers;
        pickers.retain(|keeper, _| kept.iter().any(|(kept, _)| kept == keeper));
        for (keeper, grant) in kept {
            let index = |mode: Option<PermissionMode>| {
                mode.and_then(|mode| MODES.iter().position(|each| *each == mode))
                    .map(|row| IndexPath::default().row(row))
            };
            if let Some(picker) = pickers.get_mut(&keeper) {
                if picker.shown != grant.up_to {
                    picker.shown = grant.up_to;
                    let selected = index(grant.up_to);
                    picker.mode.update(cx, |state, cx| {
                        state.set_selected_index(selected, window, cx);
                    });
                }
                continue;
            }
            let labels: Vec<SharedString> = MODES.iter().map(|mode| mode.label().into()).collect();
            let selected = index(grant.up_to);
            let state = cx.new(|cx| SelectState::new(labels, selected, window, cx));
            let picked = keeper.clone();
            let picks = cx.subscribe_in(
                &state,
                window,
                move |this, _, event: &SelectEvent<Vec<SharedString>>, _, cx| {
                    let SelectEvent::Confirm(Some(label)) = event else {
                        return;
                    };
                    let Some(mode) = MODES.iter().find(|mode| mode.label() == label.as_ref())
                    else {
                        return;
                    };
                    let mode = *mode;
                    // So a failed change, read back unchanged, resets it.
                    if let Some(picker) = this.machines.pickers.get_mut(&picked) {
                        picker.shown = Some(mode);
                    }
                    this.edit_grant(&picked, cx, |_| GrantChange {
                        up_to: Some(mode),
                        ..GrantChange::default()
                    });
                },
            );
            let folder = cx.new(|cx| InputState::new(window, cx).placeholder("/path/to/project"));
            let adds_to = keeper.clone();
            let adds = cx.subscribe_in(&folder, window, move |this, _, event, window, cx| {
                if let InputEvent::PressEnter { .. } = event {
                    this.add_folder(&adds_to, window, cx);
                }
            });
            pickers.insert(
                keeper,
                GrantPicker {
                    shown: grant.up_to,
                    mode: state,
                    folder,
                    _subscriptions: [picks, adds],
                },
            );
        }
    }

    /// Makes the change `change` makes of the grant `keeper` keeps for the
    /// other end of the link the inspector shows, as it shows now.
    fn edit_grant(
        &mut self,
        keeper: &MachineId,
        cx: &mut Context<'_, Self>,
        change: impl FnOnce(&Grant) -> GrantChange,
    ) {
        let Some(super::Inspected::Link(ends)) = self.machines.inspected.clone() else {
            return;
        };
        let mesh = self.mesh(cx);
        let Some(link) = mesh.between(&ends[0], &ends[1]) else {
            return;
        };
        let found = (0..2).find_map(|index| match link.kept(index) {
            Kept::Here {
                keeper: kept,
                peer,
                grant,
            } if kept == *keeper => Some((peer, grant)),
            _ => None,
        });
        let Some((peer, grant)) = found else {
            return;
        };
        let change = change(&grant);
        self.change_grant(keeper, peer, change, cx);
    }

    /// What the inspector shows of a machine linked with one in Rho UI,
    /// which Rho UI doesn't have: its name, and how to change what it
    /// allows.
    pub(super) fn peer_inspector(
        &self,
        id: &DaemonId,
        cx: &mut Context<'_, Self>,
    ) -> Vec<AnyElement> {
        let mesh = self.mesh(cx);
        let name = mesh
            .peers
            .iter()
            .find(|(peer, _)| peer == id)
            .map_or_else(|| id.to_string(), |(_, name)| name.clone());
        let muted = cx.theme().muted_foreground;
        let add = Button::new("peer-add")
            .outline()
            .small()
            .label("Add…")
            .accessibility_label(format!("Add {name}"))
            .on_click(cx.listener(|this, _, window, cx| this.pair_bridge_machine(window, cx)));
        let who = h_flex()
            .gap_3()
            .child(Icon::new(Lucide::Server).text_color(muted))
            .child(
                v_flex()
                    .min_w_0()
                    .child(
                        div()
                            .truncate()
                            .text_lg()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(name),
                    )
                    .child(
                        div()
                            .id("peer-state")
                            .test_support()
                            .text_sm()
                            .text_color(muted)
                            .child("Not in Rho UI. Add it to change what it allows."),
                    ),
            );
        let rows = [
            who.into_any_element(),
            h_flex().child(add).into_any_element(),
        ];
        vec![section("peer-head", None, rows).into_any_element()]
    }

    /// What the inspector shows of the link `ends` join: who it joins and
    /// how it is doing, both grants, then Unlink. Nothing once it's gone.
    pub(super) fn link_inspector(
        &self,
        ends: &[Item; 2],
        cx: &mut Context<'_, Self>,
    ) -> Vec<AnyElement> {
        let mesh = self.mesh(cx);
        let Some(link) = mesh.between(&ends[0], &ends[1]) else {
            return Vec::new();
        };
        let view = cx.entity().downgrade();
        let labels = endpoint_labels(link, &mesh, cx);
        let head = head(link, &mesh, &labels, cx);
        let columns = (0..2).map(|index| {
            let keeper = labels[index].clone();
            let other = labels[1 - index].clone();
            self.grant_column(link, index, (&keeper, &other), &view, cx)
        });
        let grants = h_flex()
            .id("link-grants")
            .w_full()
            .items_start()
            .gap_4()
            .children(columns);
        let failures: Vec<String> = link
            .halves
            .iter()
            .flatten()
            .filter_map(|half| {
                self.machines
                    .links
                    .failure(&half.keeper, &half.link.machine, cx)
            })
            .collect();
        let failure = (!failures.is_empty())
            .then(|| failures.join("\n"))
            .map(|failure| {
                div()
                    .id("link-failure")
                    .test_support()
                    .aria_label(failure.clone())
                    .text_sm()
                    .text_color(cx.theme().danger)
                    .child(failure)
                    .into_any_element()
            });
        let started = self.started_section(link, &labels, &view, cx);
        let unlink = {
            let (ends, labels) = (link.ends.clone(), labels.clone());
            h_flex().child(
                Button::new("mesh-unlink")
                    .outline()
                    .danger()
                    .icon(Lucide::Unlink)
                    .label("Unlink…")
                    .accessibility_label(format!("Unlink {} and {}", labels[0], labels[1]))
                    .disabled(link.reached().is_none())
                    .on_click(move |_, window, cx| {
                        confirm_unlink(&ends, &labels, &view, window, cx);
                    }),
            )
        };
        [
            head,
            section("link-grants-section", None, [grants.into_any_element()]).into_any_element(),
        ]
        .into_iter()
        .chain(started)
        .chain(failure)
        .chain([unlink.into_any_element()])
        .collect()
    }

    /// How many sessions each end of `link` started on the other, named
    /// `labels`, each with Show; nothing when neither started any.
    fn started_section(
        &self,
        link: &Linked,
        labels: &[SharedString; 2],
        view: &WeakEntity<Self>,
        cx: &App,
    ) -> Option<AnyElement> {
        let started = (0..2).filter_map(|from| {
            let on = 1 - from;
            let count = self
                .machines
                .links
                .started(&link.ends[from], &link.ends[on], cx)
                .len();
            (count > 0).then(|| {
                let noun = if count == 1 { "session" } else { "sessions" };
                let words = format!(
                    "{count} {noun} on {} started from {}",
                    labels[on], labels[from]
                );
                let ends = (link.ends[from].clone(), link.ends[on].clone());
                let view = view.clone();
                h_flex()
                    .id(SharedString::from(format!("link-started-{from}")))
                    .test_support()
                    .aria_label(SharedString::from(words.clone()))
                    .gap_2()
                    .text_sm()
                    .child(div().min_w_0().truncate().child(words))
                    .child(
                        Button::new(SharedString::from(format!("link-started-show-{from}")))
                            .ghost()
                            .small()
                            .label("Show")
                            .on_click(move |_, window, cx| {
                                let _ = view.update(cx, |this, cx| {
                                    this.show_started(&ends.0, &ends.1, window, cx);
                                });
                            }),
                    )
                    .into_any_element()
            })
        });
        let started: Vec<AnyElement> = started.collect();
        (!started.is_empty()).then(|| section("link-started", None, started).into_any_element())
    }

    /// The column of the grant end `index` keeps, named `labels.0`, for
    /// what `labels.1`'s agents may do there.
    fn grant_column(
        &self,
        link: &Linked,
        index: usize,
        (keeper_label, other): (&SharedString, &SharedString),
        view: &WeakEntity<Self>,
        cx: &App,
    ) -> AnyElement {
        let theme = cx.theme();
        let icon = match &link.ends[index] {
            Item::Machine(id) => Icon::from(cx.global::<Settings>().icon(id)),
            Item::Devices(_) | Item::Client(..) | Item::MoreClients(_) | Item::Peer(_) => {
                Icon::new(Lucide::Server)
            }
        };
        let title = v_flex()
            .gap(space::PART)
            .child(
                h_flex()
                    .gap_2()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(icon.small())
                    .child(format!("On {keeper_label}")),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(format!("{other}'s agents may")),
            );
        let id = SharedString::from(format!("grant-kept-{}", element_key(&link.ends[index])));
        let read_only = |grant: Option<Grant>, why: String| -> Vec<AnyElement> {
            let mut rows: Vec<AnyElement> = grant
                .as_ref()
                .map(grant_words)
                .into_iter()
                .flatten()
                .map(|line| div().text_sm().child(line).into_any_element())
                .collect();
            rows.push(
                div()
                    .id(id)
                    .test_support()
                    .aria_label(SharedString::from(why.clone()))
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(why)
                    .into_any_element(),
            );
            rows
        };
        let rows = match (link.kept(index), &link.ends[index]) {
            (Kept::Here { keeper, grant, .. }, _) => self.editable_rows(&keeper, &grant, view, cx),
            (Kept::Newer(grant), end) => {
                let mut rows = read_only(
                    Some(grant),
                    format!("Set by a newer Rho. Update Rho on {keeper_label} to change it."),
                );
                if let Item::Machine(keeper) = end {
                    let place = format!("grant-{keeper}");
                    rows.push(UpdateRho::new(&place, keeper).into_any_element());
                }
                rows
            }
            (Kept::Reported(grant), Item::Peer(_)) => read_only(
                grant,
                format!("Kept on {keeper_label}. Add it to Rho UI to change it."),
            ),
            (Kept::Reported(grant), _) if link.asleep() => read_only(
                grant,
                format!("Kept on {keeper_label}. Change it when {keeper_label} is awake."),
            ),
            (Kept::Reported(grant), _) => read_only(
                grant,
                format!("Kept on {keeper_label}. Change it once Rho UI reaches {keeper_label}."),
            ),
        };
        v_flex()
            .flex_1()
            .min_w_0()
            .gap_3()
            .child(title)
            .children(rows)
            .into_any_element()
    }

    /// The controls of the grant `keeper` keeps: whether the other machine
    /// may drive sessions there, up to which mode, in which folders.
    fn editable_rows(
        &self,
        keeper: &MachineId,
        grant: &Grant,
        view: &WeakEntity<Self>,
        cx: &App,
    ) -> Vec<AnyElement> {
        let sessions = {
            let (view, keeper) = (view.clone(), keeper.clone());
            Switch::new(SharedString::from(format!("grant-sessions-{keeper}")))
                .accessibility_label(list::control_name(
                    "Start and talk to sessions",
                    &keeper,
                    cx,
                ))
                .checked(grant.sessions)
                .on_click(move |on: &bool, _, cx| {
                    let on = *on;
                    let _ = view.update(cx, |this, cx| {
                        this.edit_grant(&keeper, cx, |_| GrantChange {
                            sessions: Some(on),
                            ..GrantChange::default()
                        });
                    });
                })
        };
        let mode = self.machines.pickers.get(keeper).map(|picker| {
            Select::new(&picker.mode)
                .id(SharedString::from(format!("grant-mode-{keeper}")))
                .small()
                .accessibility_label(list::control_name("Most permissive mode", keeper, cx))
                .placeholder("Set by a newer Rho")
                .disabled(grant.up_to.is_none())
                .into_any_element()
        });
        let folders = self.folder_chips(keeper, grant, view, cx);
        let mut rows = vec![Row::new("Start and talk to sessions", sessions).into_any_element()];
        rows.extend(mode.map(|mode| {
            Row::new("Most permissive mode", mode)
                .vertical()
                .into_any_element()
        }));
        rows.push(Row::new("Folders", folders).vertical().into_any_element());
        rows
    }

    /// The folders `keeper` lets the other machine's sessions work in, as
    /// removable chips, or "Any folder" or "No folder", then Add folder,
    /// and Any folder while it allows fewer.
    fn folder_chips(
        &self,
        keeper: &MachineId,
        grant: &Grant,
        view: &WeakEntity<Self>,
        cx: &App,
    ) -> AnyElement {
        let words = |words: &'static str| {
            div()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(words)
                .into_any_element()
        };
        let chips: Vec<AnyElement> = match &grant.folders {
            Folders::Any => vec![words("Any folder")],
            Folders::Only(folders) if folders.is_empty() => vec![words("No folder")],
            Folders::Only(folders) => folders
                .iter()
                .enumerate()
                .map(|(index, folder)| {
                    let (view, keeper) = (view.clone(), keeper.clone());
                    let shown = folder.display().to_string();
                    // The last stays: Rho keeps no grant of no folder.
                    let remove = without_folder(folders, folder).map(|left| {
                        Button::new(SharedString::from(format!(
                            "grant-folder-remove-{keeper}={index}"
                        )))
                        .ghost()
                        .xsmall()
                        .icon(Lucide::X)
                        .accessibility_label(format!("Remove {shown}"))
                        .on_click(move |_, _, cx| {
                            let _ = view.update(cx, |this, cx| {
                                this.edit_grant(&keeper, cx, |_| GrantChange {
                                    folders: Some(left.clone()),
                                    ..GrantChange::default()
                                });
                            });
                        })
                    });
                    Tag::secondary()
                        .small()
                        .child(h_flex().gap_1().child(shown).children(remove))
                        .into_any_element()
                })
                .collect(),
        };
        let add = self.machines.pickers.get(keeper).map(|picker| {
            let (view, keeper, input) = (view.clone(), keeper.clone(), picker.folder.clone());
            Popover::new(SharedString::from(format!("grant-folder-add-{keeper}")))
                .anchor(Anchor::TopLeft)
                .trigger(
                    Button::new(SharedString::from(format!("grant-folder-{keeper}")))
                        .ghost()
                        .small()
                        .icon(Lucide::FolderPlus)
                        .label("Add folder"),
                )
                .content(move |_, _, cx| {
                    folder_field(&input, &keeper, &view, cx).into_any_element()
                })
        });
        // Removing folders never widens a grant: back to any folder only
        // when asked.
        let any = matches!(grant.folders, Folders::Only(_)).then(|| {
            let (view, keeper) = (view.clone(), keeper.clone());
            Button::new(SharedString::from(format!("grant-folder-any-{keeper}")))
                .ghost()
                .small()
                .icon(Lucide::FolderOpen)
                .label("Any folder")
                .on_click(move |_, _, cx| {
                    let _ = view.update(cx, |this, cx| {
                        this.edit_grant(&keeper, cx, |_| GrantChange {
                            folders: Some(Folders::Any),
                            ..GrantChange::default()
                        });
                    });
                })
        });
        v_flex()
            .gap_1()
            .child(h_flex().flex_wrap().gap_1().children(chips))
            .child(h_flex().gap_1().children(add).children(any))
            .into_any_element()
    }

    /// Adds the folder typed into Add folder's field to the grant `keeper`
    /// keeps, and empties the field.
    fn add_folder(&mut self, keeper: &MachineId, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(input) = (self.machines.pickers.get(keeper)).map(|picker| picker.folder.clone())
        else {
            return;
        };
        let typed = input.read(cx).value().trim().to_owned();
        if typed.is_empty() {
            return;
        }
        input.update(cx, |input, cx| input.set_value("", window, cx));
        self.edit_grant(keeper, cx, |grant| GrantChange {
            folders: Some(with_folder(&grant.folders, PathBuf::from(typed))),
            ..GrantChange::default()
        });
    }
}

/// `folders` without `folder`; `None` for the last: Rho keeps no grant of
/// no folder, and dropping the list would allow any.
fn without_folder(folders: &[PathBuf], folder: &Path) -> Option<Folders> {
    let left: Vec<PathBuf> = folders
        .iter()
        .filter(|kept| *kept != folder)
        .cloned()
        .collect();
    (!left.is_empty()).then_some(Folders::Only(left))
}

/// `folders` with `folder`, which narrows any folder to it alone.
fn with_folder(folders: &Folders, folder: PathBuf) -> Folders {
    match folders {
        Folders::Only(folders) if folders.contains(&folder) => Folders::Only(folders.clone()),
        Folders::Only(folders) => Folders::Only(folders.iter().cloned().chain([folder]).collect()),
        Folders::Any => Folders::Only(vec![folder]),
    }
}

/// Add folder's field: a folder on `keeper`, which Add adds.
fn folder_field(
    input: &Entity<InputState>,
    keeper: &MachineId,
    view: &WeakEntity<SettingsView>,
    cx: &App,
) -> impl IntoElement {
    let clicked = (keeper.clone(), view.clone());
    let field = Input::new(input)
        .id(SharedString::from(format!("grant-folder-path-{keeper}")))
        .aria_label(list::control_name("Folder", keeper, cx))
        .w(gpui_kit::rems(16.))
        .max_w_full();
    // Enter adds the folder and goes no further: the dialog would take it for
    // a Confirm, which closes the popover the field is in.
    let field = div()
        .flex_shrink_1()
        .min_w_0()
        .on_action(|_: &Enter, _, _| {})
        .child(field);
    h_flex().max_w_full().gap_2().child(field).child(
        Button::new(SharedString::from(format!("grant-folder-confirm-{keeper}")))
            .primary()
            .small()
            .label("Add")
            .on_click(move |_, window, cx| {
                let (keeper, view) = &clicked;
                let _ = view.update(cx, |this, cx| this.add_folder(keeper, window, cx));
            }),
    )
}

/// What a link's head says: its two machines, then how it is doing, each
/// state once: the chip's words and "Up since …" while it is up, "Asleep
/// since …" or "Unreachable since …" while the far machine is away, else
/// the chip's words alone.
fn head(link: &Linked, mesh: &Mesh, labels: &[SharedString; 2], cx: &App) -> AnyElement {
    let theme = cx.theme();
    let state = match link.state() {
        LinkState::Online { since, .. } => {
            format!(
                "{} · Up since {}",
                chip_words(link, mesh, cx),
                clock(*since)
            )
        }
        _ => link
            .presence()
            .and_then(Presence::words)
            .unwrap_or_else(|| chip_words(link, mesh, cx)),
    };
    let names = h_flex()
        .gap_2()
        .text_lg()
        .font_weight(FontWeight::SEMIBOLD)
        .child(div().min_w_0().truncate().child(labels[0].clone()))
        .child(Icon::new(Lucide::ArrowLeftRight).text_color(theme.muted_foreground))
        .child(div().min_w_0().truncate().child(labels[1].clone()));
    let state = div()
        .id("link-state")
        .test_support()
        .aria_label(SharedString::from(state.clone()))
        .text_sm()
        .text_color(theme.muted_foreground)
        .child(state);
    v_flex()
        .id("link-head")
        .pr(HIDE_ROOM)
        .gap(space::PART)
        .child(names)
        .child(state)
        .into_any_element()
}

/// Asks before unlinking the machines `ends` join, saying what that does;
/// Unlink unlinks them.
fn confirm_unlink(
    ends: &[Item; 2],
    labels: &[SharedString; 2],
    view: &WeakEntity<SettingsView>,
    window: &mut Window,
    cx: &mut App,
) {
    let (ends, view) = (ends.clone(), view.clone());
    Confirmation {
        icon: Lucide::Unlink,
        stakes: Stakes::Loss,
        title: format!("Unlink {} and {}?", labels[0], labels[1]).into(),
        consequence: "Agents on each stop reaching the other.".into(),
        confirm: "Unlink".into(),
    }
    .ask(window, cx, move |_, cx| {
        let _ = view.update(cx, |this, cx| this.unlink(&ends, cx));
    });
}

/// What an end's element IDs end with.
pub(super) fn element_key(item: &Item) -> String {
    match item {
        Item::Machine(id) | Item::Devices(id) | Item::Client(id, _) | Item::MoreClients(id) => {
            id.to_string()
        }
        Item::Peer(daemon) => format!("peer-{daemon}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The last folder can't be removed, which would leave a grant Rho
    /// refuses or one that allows any folder.
    #[test]
    fn the_last_folder_stays() {
        let both = [PathBuf::from("/a"), PathBuf::from("/b")];
        assert_eq!(
            without_folder(&both, Path::new("/a")),
            Some(Folders::Only(vec![PathBuf::from("/b")]))
        );
        assert_eq!(without_folder(&both[1..], Path::new("/b")), None);
    }
}
