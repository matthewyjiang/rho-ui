//! The Worktrees page: the git worktrees the chosen machine's Rho added
//! for sessions, by project, each named by its session and saying what a
//! prune would do with it; and Remove, which prunes them as
//! `rho worktrees prune` does (see [`crate::worktrees`]). Opening Settings,
//! or picking a machine, checks them afresh; the refresh beside the title
//! checks again.
//!
//! Each row that can be deleted has a checkbox and Delete…, whose dialog says
//! what that would lose ([`words`]). Folders that are no longer worktrees have
//! a section of their own.
//!
//! Every machine's Rho keeps its own worktrees: the page shows those of
//! the machine picked for all of Settings.

mod folder_row;
mod words;

use std::{collections::BTreeSet, path::Path};

use crate::settings_view::{Destination, Section};
use gpui_kit::component::{
    button::Button, h_flex, setting::SettingItem, Disableable as _, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, Context, Div, Entity, ParentElement as _, SharedString, Styled as _, Subscription,
    WeakEntity, Window,
};
use rho_ui_core::{WorktreeContents, WorktreeFolder, WorktreeVerdict};

use super::{
    described, narrow::Front, navigation::refresh_button, nothing, unreachable_section,
    SettingsView, Tab,
};
use crate::{
    confirm,
    design::{problem_line, space, TOOL},
    machines::{MachineId, Machines},
    repo::folder_name,
    sidebar::SidebarView,
    time,
    words::counted,
    worktrees::{ChangedSince, Confirmed, Deletable, Listing, Pass, Worktrees},
};
use folder_row::{folder_title, Controls, FolderRow};
use words::{Asked, Asking};

/// What the page reads.
pub(super) struct WorktreesFields {
    worktrees: Entity<Worktrees>,
    /// The listed sessions, whose titles name their worktrees.
    sidebar: Entity<SidebarView>,
    /// The folders ticked on the machine shown, by name.
    ticked: BTreeSet<String>,
    _subscriptions: [Subscription; 4],
}

impl WorktreesFields {
    pub(super) fn new(
        machines: &Entity<Machines>,
        worktrees: Entity<Worktrees>,
        sidebar: Entity<SidebarView>,
        window: &Window,
        cx: &mut Context<'_, SettingsView>,
    ) -> Self {
        let subscriptions = [
            cx.observe(&worktrees, |this, _, cx| {
                this.drop_stale_ticks(cx);
                cx.notify();
            }),
            cx.subscribe_in(
                &worktrees,
                window,
                |this, _, changed: &ChangedSince, window, cx| {
                    this.ask_again(changed, window, cx);
                },
            ),
            // A session's title arriving.
            cx.observe(&sidebar, |_, _, cx| cx.notify()),
            // A machine connecting: check it, if it is the one shown.
            cx.observe(machines, |this, _, cx| {
                let machine = this.machine(cx);
                this.worktrees
                    .worktrees
                    .update(cx, |worktrees, cx| worktrees.ensure_checked(&machine, cx));
                cx.notify();
            }),
        ];
        Self {
            worktrees,
            sidebar,
            ticked: BTreeSet::new(),
            _subscriptions: subscriptions,
        }
    }

    /// Checks `machine`'s worktrees afresh.
    pub(super) fn check(&self, machine: &MachineId, cx: &mut App) {
        self.worktrees
            .update(cx, |worktrees, cx| worktrees.check(machine, cx));
    }

    /// Unticks every folder, as another machine's are shown.
    pub(super) fn clear_ticks(&mut self) {
        self.ticked.clear();
    }
}

impl SettingsView {
    pub(super) fn worktrees_page(&self, cx: &mut Context<'_, Self>) -> Destination {
        let machine = self.machine(cx);
        let view = cx.entity().downgrade();
        let machines = self.machine_list.read(cx);
        let mut page = Destination::new();
        if let Some(status) = unreachable_section(machines, &machine) {
            return page.group(status);
        }
        let state = self.worktrees.worktrees.read(cx);
        let running = state.running(&machine);
        let (worktrees, shown) = (self.worktrees.worktrees.clone(), machine.clone());
        let sizes_due = state.sizes_due(&machine);
        page = page.tools(move |window, cx| {
            let (refreshed, machine) = (worktrees.clone(), shown.clone());
            let refresh = refresh_button("worktrees-refresh")
                .loading(running == Some(Pass::Check))
                .disabled(running.is_some())
                .on_click(move |_, _, cx| {
                    refreshed.update(cx, |worktrees, cx| worktrees.refresh(&machine, cx));
                });
            // Settings builds every page and draws the one on screen, which is
            // when its sizes are worth reading every file for.
            if sizes_due {
                let (worktrees, machine) = (worktrees.clone(), shown.clone());
                window.defer(cx, move |_, cx| {
                    worktrees.update(cx, |worktrees, cx| worktrees.measure(&machine, cx));
                });
            }
            h_flex().child(refresh)
        });
        let mut sections = Vec::new();
        let mut merged = 0;
        let listing = state.listing(&machine);
        let is_reading = matches!(listing, Some(Listing::Unchecked) | None);
        // What it is doing or has done, or why it couldn't.
        let said = match listing {
            Some(Listing::Unchecked) | None => Some(nothing("Checking worktrees…")),
            Some(Listing::Failed(why)) => Some(described(
                nothing("Couldn't check worktrees"),
                Some(why.to_string()),
            )),
            Some(Listing::Listed {
                folders,
                pruned: removed,
            }) => {
                sections = self.folder_sections(&machine, folders, running, cx);
                merged = count_merged(folders);
                let none = sections.is_empty().then(|| nothing("No worktrees"));
                removed.map(pruned).or(none)
            }
        };
        let mut top = Vec::from_iter(said);
        let kept: Vec<String> = state.kept(&machine).map(words::kept).collect();
        if !kept.is_empty() {
            let kept = SharedString::from(kept.join("\n"));
            let keywords = [kept.clone()];
            top.push(
                SettingItem::render(move |_, _, cx| {
                    problem_line("worktrees-kept", kept.clone(), cx)
                })
                .keywords(keywords),
            );
        }
        let top =
            (!top.is_empty()).then(|| Section::new().when(is_reading, Section::reading).items(top));
        let action = Action {
            worktrees: self.worktrees.worktrees.clone(),
            machine,
            view,
            ticked: self.worktrees.ticked.len(),
            merged,
            running,
        };
        page.groups(top).groups(sections).action(
            &["prune", "remove merged", "clean up", "delete"],
            move |_, _| action.buttons(),
        )
    }

    /// `folders` by project, then those that are no longer worktrees, then
    /// those Rho can't identify, each the longest unused first.
    fn folder_sections(
        &self,
        machine: &MachineId,
        folders: &[WorktreeFolder],
        running: Option<Pass>,
        cx: &Context<'_, Self>,
    ) -> Vec<Section> {
        let sidebar = self.worktrees.sidebar.read(cx);
        let now = time::now_unix();
        let view = cx.entity().downgrade();
        let rows = |mut folders: Vec<&WorktreeFolder>| {
            folders.sort_by_key(|folder| folder.used_at.unwrap_or(u64::MAX));
            folders
                .into_iter()
                .map(|folder| {
                    let controls = Controls {
                        ticked: self.worktrees.ticked.contains(&folder.name),
                        busy: running.is_some(),
                    };
                    let title = folder_title(folder, machine, sidebar);
                    FolderRow::new(folder, title, controls, now).item(view.clone())
                })
                .collect::<Vec<_>>()
        };
        let mut projects: Vec<(&Path, Vec<&WorktreeFolder>)> = Vec::new();
        let (mut leftovers, mut others) = (Vec::new(), Vec::new());
        for folder in folders {
            match &folder.contents {
                WorktreeContents::Worktree { origin, .. } => {
                    add_to_project(&mut projects, origin, folder);
                }
                WorktreeContents::Leftover => leftovers.push(folder),
                _ => others.push(folder),
            }
        }
        let projects = projects
            .into_iter()
            .map(|(project, folders)| (folder_name(project), folders));
        projects
            .chain([
                ("Leftover folders".into(), leftovers),
                ("Other folders".into(), others),
            ])
            .filter(|(_, folders)| !folders.is_empty())
            .map(|(name, folders)| Section::named(name).items(rows(folders)))
            .collect()
    }

    /// Unticks the folders of the machine shown that are gone or can no
    /// longer be deleted.
    fn drop_stale_ticks(&mut self, cx: &App) {
        let machine = self.machine(cx);
        let folders = self.worktrees.worktrees.read(cx).folders(&machine);
        self.worktrees.ticked.retain(|name| {
            folders
                .iter()
                .any(|folder| folder.name == *name && Deletable::of(folder).is_some())
        });
    }

    fn toggle(&mut self, name: &str, cx: &mut Context<'_, Self>) {
        if !self.worktrees.ticked.remove(name) {
            self.worktrees.ticked.insert(name.to_owned());
        }
        cx.notify();
    }

    /// Asks whether to delete the folders `picks` picks of those shown.
    fn ask_to_delete(
        &self,
        picks: impl Fn(&WorktreeFolder) -> bool,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let machine = self.machine(cx);
        let folders = self.worktrees.worktrees.read(cx).folders(&machine);
        let picked = folders
            .iter()
            .filter(|folder| picks(folder))
            .filter_map(Deletable::of)
            .collect();
        self.ask(machine, picked, Asking::Picked, window, cx);
    }

    /// Asks again about the folders that changed after the user confirmed
    /// deleting them, if the page still shows their machine and no
    /// other dialog is over Settings: a click meant for that one would
    /// confirm this. The machine's page says why they stayed either way.
    fn ask_again(&self, changed: &ChangedSince, window: &mut Window, cx: &mut Context<'_, Self>) {
        let on_page = self.front(window) != Front::List
            && self.panel.read(cx).selected_index().page_ix == Tab::Worktrees.index();
        if !on_page
            || self.rho_scope(cx) != crate::shared_changes::Scope::One(changed.machine.clone())
            || confirm::open_dialogs(cx) > 1
        {
            return;
        }
        let asking = Asking::Changed {
            deleted: changed.deleted,
            kept: changed.kept,
        };
        let folders = changed.folders.clone();
        self.ask(changed.machine.clone(), folders, asking, window, cx);
    }

    /// Asks whether to delete `folders` of `machine`, and has its daemon
    /// delete them, as they were shown here, once confirmed.
    fn ask(
        &self,
        machine: MachineId,
        folders: Vec<Deletable>,
        asking: Asking,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if folders.is_empty() {
            return;
        }
        let sidebar = self.worktrees.sidebar.read(cx);
        let mut asked: Vec<Asked> = folders
            .into_iter()
            .map(|folder| Asked {
                title: folder_title(&folder.folder, &machine, sidebar),
                folder,
            })
            .collect();
        let question = words::question(&mut asked, asking, time::now_unix());
        let worktrees = self.worktrees.worktrees.clone();
        let shown_at = worktrees.read(cx).address(&machine);
        question.ask(window, cx, move |_, cx| {
            let confirmed = asked
                .into_iter()
                .map(|one| Confirmed {
                    folder: one.folder.to_delete(),
                    title: one.title,
                })
                .collect();
            worktrees.update(cx, |worktrees, cx| {
                worktrees.delete(&machine, shown_at, confirmed, cx);
            });
        });
    }
}

/// How many of `folders` a prune removes.
fn count_merged(folders: &[WorktreeFolder]) -> usize {
    let is_merged = |folder: &&WorktreeFolder| {
        matches!(
            &folder.contents,
            WorktreeContents::Worktree {
                verdict: WorktreeVerdict::Merged { .. },
                ..
            }
        )
    };
    folders.iter().filter(is_merged).count()
}

/// What a prune that removed `removed` worktrees did.
fn pruned(removed: usize) -> SettingItem {
    nothing(match removed {
        0 => "Nothing was removed".to_owned(),
        _ => format!("Removed {}", counted(removed, "worktree")),
    })
}

/// What the page's title offers: to remove the merged worktrees, or, once
/// some folders are ticked, to delete those.
struct Action {
    worktrees: Entity<Worktrees>,
    machine: MachineId,
    view: WeakEntity<SettingsView>,
    /// How many folders are ticked.
    ticked: usize,
    /// How many worktrees a prune removes.
    merged: usize,
    running: Option<Pass>,
}

impl Action {
    fn buttons(&self) -> Div {
        let buttons = h_flex().gap(space::SIBLING);
        if self.ticked > 0 {
            return buttons.child(self.clear()).child(self.delete());
        }
        buttons.children((self.merged > 0).then(|| self.remove()))
    }

    fn clear(&self) -> Button {
        let view = self.view.clone();
        Button::new("worktrees-clear")
            .outline()
            .with_size(TOOL)
            .label("Clear")
            .on_click(move |_, _, cx| {
                let _ = view.update(cx, |this, cx| {
                    this.worktrees.clear_ticks();
                    cx.notify();
                });
            })
    }

    fn delete(&self) -> Button {
        let view = self.view.clone();
        Button::new("worktrees-delete")
            .outline()
            .with_size(TOOL)
            .label(format!("Delete {}…", self.ticked))
            .loading(self.running == Some(Pass::Delete))
            .disabled(self.running.is_some())
            .on_click(move |_, window, cx| {
                let _ = view.update(cx, |this, cx| {
                    let ticked = &this.worktrees.ticked;
                    this.ask_to_delete(|folder| ticked.contains(&folder.name), window, cx);
                });
            })
    }

    fn remove(&self) -> Button {
        let (worktrees, machine) = (self.worktrees.clone(), self.machine.clone());
        let merged = self.merged;
        Button::new("worktrees-remove")
            .outline()
            .with_size(TOOL)
            .label(format!("Remove {merged} merged…"))
            .loading(self.running == Some(Pass::Prune))
            .disabled(self.running.is_some())
            .on_click(move |_, window, cx| {
                let (worktrees, machine) = (worktrees.clone(), machine.clone());
                words::prune(merged).ask(window, cx, move |_, cx| {
                    worktrees.update(cx, |worktrees, cx| worktrees.prune(&machine, cx));
                });
            })
    }
}

/// Adds `worktree` to those added from `origin`, projects being in the
/// order each first comes.
fn add_to_project<'a, T>(
    projects: &mut Vec<(&'a Path, Vec<&'a T>)>,
    origin: &'a Path,
    worktree: &'a T,
) {
    match projects.iter_mut().find(|(project, _)| *project == origin) {
        Some((_, of)) => of.push(worktree),
        None => projects.push((origin, vec![worktree])),
    }
}
