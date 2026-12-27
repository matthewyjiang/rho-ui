//! The folders the bot may read for a channel: those of its own machine and
//! of the machines linked with it, in one list, each with its machine where
//! there are several.

use super::*;
use std::path::{Path, PathBuf};

use crate::{folders::PathStyle, repo::folder_name, workspaces::tilde};
use rho_ui_core::{BotFolder, Daemon, DaemonId, DaemonIdentity, Folders, Kind, LinkState};

impl ChannelRow {
    pub(super) fn can_read(&self, options: &RenderOptions, cx: &App) -> Div {
        let rows = self.channel.can_read.iter().map(|folder| {
            let (icon, tag) = if folder.lead.is_some() { NOTES } else { FOLDER };
            let on = folder.machine.as_ref();
            let (machine, tag_of) = self.machine_of(on, cx);
            let home = self.workspaces.read(cx).home(&machine);
            let name =
                (folder.lead.clone()).unwrap_or_else(|| tilde(&folder.path, home.as_deref()));
            let control = self.disallow(folder, &name);
            Line {
                id: self
                    .key
                    .element(&format!("bot-folder-{}", key(folder)))
                    .to_string(),
                icon,
                name,
                told_by: None,
                tag,
                machine: tag_of,
                unusable: on.and_then(|on| self.unusable(&on.id, &folder.path, cx)),
            }
            .render(control, options, cx)
        });
        let none = self.channel.can_read.is_empty();
        let row = self.clone();
        v_flex()
            .items_start()
            .gap(space::SIBLING)
            .children((!none).then(|| table(rows, cx)))
            // With no row to name, the part's name is on the button's line.
            .child(
                h_flex().when(none, |line| line.h(LIST_ROW)).child(
                    add_button(self.id("add-folder"))
                        .accessibility_label(format!("Add a folder for {}", self.name))
                        .on_click(move |_, window, cx| {
                            let choices = row.folders(cx);
                            pick::open(
                                &row.bots,
                                &row.key,
                                "Search projects and leads' notes",
                                "No projects or notes to add",
                                window,
                                cx,
                                async move |_, _| Ok(choices),
                            );
                        }),
                ),
            )
    }

    /// The machine a folder is on, `on` as the bot's names a linked one, and
    /// what shows beside it.
    fn machine_of(&self, on: Option<&DaemonIdentity>, cx: &App) -> (MachineId, Option<MachineTag>) {
        let machines = self.machines.read(cx);
        let machine = on.map_or_else(|| self.key.machine.clone(), |on| self.known_as(&on.id, cx));
        let tag = match on {
            // Not one of the settings': its own name for itself.
            Some(on) if machines.get(&machine).is_none() => Some(MachineTag {
                label: on.name.clone().into(),
                icon: machines.icon(&machine),
                asleep: false,
            }),
            _ => machines.tag(&machine),
        };
        (machine, tag)
    }

    /// The machine that Rho UI knows `daemon` as.
    fn known_as(&self, daemon: &DaemonId, cx: &App) -> MachineId {
        self.sidebar.read(cx).list().machine_of(daemon)
    }

    /// Why the bot can't use the folder at `path` on the linked machine `on`,
    /// as far as is known.
    fn unusable(&self, on: &DaemonId, path: &Path, cx: &App) -> Option<&'static str> {
        const OLD: &str = "Needs a newer Rho there";
        let mut may_there = None;
        if let Some(links) = self.machines.read(cx).links_of(&self.key.machine) {
            let Some(link) = links.into_iter().find(|link| link.machine == *on) else {
                return Some("Not linked");
            };
            match link.state {
                LinkState::Unlinked { .. } => return Some("Not linked"),
                LinkState::NeedsUpdate { .. } => return Some(OLD),
                _ if link.may_there.as_ref().is_some_and(|may| !may.sessions) => {
                    return Some("Its link allows no sessions");
                }
                LinkState::Connecting
                | LinkState::Asleep { .. }
                | LinkState::Unreachable { .. } => return Some("Not connected"),
                _ => {}
            }
            may_there = link.may_there;
        }
        let known_as = self.known_as(on, cx);
        let there = self.bots.read(cx).daemon(&known_as)?;
        // Known once it is connected.
        let style = self.workspaces.read(cx).path_style(&known_as);
        if may_there.is_some_and(|may| !allows(&may.folders, path, style)) {
            return Some("Not allowed by its link");
        }
        (!there.info().shares_folders()).then_some(OLD)
    }

    /// The projects and leads to pick from, that the bot can use: of its own
    /// machine first, then of each linked with it.
    fn folders(&self, cx: &App) -> Vec<Choice> {
        let bots = self.bots.read(cx);
        let identity = |machine: &MachineId| {
            let daemon = bots.daemon(machine)?;
            Some(daemon.info().identity()?.id.clone())
        };
        let own = identity(&self.key.machine);
        let machines = self.machines.read(cx);
        let shares = |daemon: Daemon| daemon.info().shares_folders();
        let uses_theirs = bots.daemon(&self.key.machine).is_some_and(shares)
            && machines.links_of(&self.key.machine).is_some();
        let others = machines.iter().filter(|_| uses_theirs);
        let others = others.filter_map(|machine| {
            let on = identity(&machine.id)?;
            // One may be reached as two machines.
            let is_own = machine.id == self.key.machine || own.as_ref() == Some(&on);
            (!is_own).then(|| (machine.id.clone(), Some(on)))
        });
        let all = [(self.key.machine.clone(), None)].into_iter().chain(others);
        all.flat_map(|(machine, on)| self.folders_on(&machine, on.as_ref(), cx))
            .collect()
    }

    fn folders_on(&self, machine: &MachineId, on: Option<&DaemonId>, cx: &App) -> Vec<Choice> {
        let home = self.workspaces.read(cx).home(machine);
        let tag = self.machines.read(cx).tag(machine);
        let leads = self.sidebar.read(cx).rows();
        let leads = leads.filter(|row| row.kind == Kind::Lead && row.id.machine == *machine);
        let leads = leads.map(|row| Offer {
            path: row.cwd.clone(),
            name: row.display_title().to_string(),
            detail: None,
            mark: NOTES,
        });
        let roots = self.projects.read(cx).roots();
        let roots = roots.filter(|root| root.machine == *machine);
        let roots = roots.map(|root| Offer {
            path: root.path.clone(),
            name: folder_name(&root.path),
            detail: Some(tilde(&root.path, home.as_deref()).into()),
            mark: FOLDER,
        });
        let has = |id: &str| self.channel.can_read.iter().any(|folder| key(folder) == id);
        let offers = leads
            .chain(roots)
            .map(|offer| (key_of(on, &offer.path), offer));
        let new = offers.filter(|(id, offer)| {
            let usable = |on| self.unusable(on, &offer.path, cx).is_none();
            !has(id) && on.is_none_or(usable)
        });
        new.map(|(id, offer)| Choice {
            icon: offer.mark.0,
            label: offer.name.into(),
            detail: offer.detail,
            tag: offer.mark.1,
            machine: tag.clone(),
            id,
            channel: self.channel.id.clone(),
            change: BotChannelChange::CanRead {
                machine: on.cloned(),
                path: offer.path,
                allowed: true,
            },
        })
        .collect()
    }

    fn disallow(&self, folder: &BotFolder, name: &str) -> Button {
        let change = BotChannelChange::CanRead {
            machine: folder.machine.as_ref().map(|on| on.id.clone()),
            path: folder.path.clone(),
            allowed: false,
        };
        let remove = self.changes(change, format!("Couldn't remove {name}"));
        Button::new(self.key.element(&format!("bot-unread-{}", key(folder))))
            .ghost()
            .with_size(TOOL)
            .icon(Lucide::X)
            .accessibility_label(format!("Remove {name}"))
            .on_click(move |_, window, cx| remove(window, cx))
    }
}

/// Whether `folders` of a link's grant hold `path`, both in `style`.
fn allows(folders: &Folders, path: &Path, style: PathStyle) -> bool {
    match folders {
        Folders::Any => true,
        Folders::Only(roots) => roots.iter().any(|root| style.under(path, root)),
    }
}

/// A project or a lead's folder to pick.
struct Offer {
    path: PathBuf,
    name: String,
    /// What tells a project from another of its name.
    detail: Option<SharedString>,
    mark: Mark,
}

/// What shows a lead's folder from another: as its notes, since the lead
/// that gets work is chosen apart ([`ChannelRow::lead`]).
type Mark = (Lucide, Option<&'static str>);
const NOTES: Mark = (Lucide::NotebookText, Some("Notes"));
const FOLDER: Mark = (Lucide::Folder, None);

/// What tells `folder` from every other.
fn key(folder: &BotFolder) -> String {
    key_of(folder.machine.as_ref().map(|on| &on.id), &folder.path)
}

/// What tells the folder at `path` from every other: the same path may be on
/// two machines, `on` a linked one or the bot's own.
fn key_of(on: Option<&DaemonId>, path: &Path) -> String {
    let path = path.display();
    match on {
        Some(on) => format!("{on}:{path}"),
        None => path.to_string(),
    }
}
