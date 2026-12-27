//! The Worktrees page: the git worktrees the chosen machine's Rho added
//! for sessions, by project, each named by its session and saying what a
//! prune would do with it; and Remove, which prunes them as
//! `rho worktrees prune` does (see [`crate::worktrees`]). Opening Settings,
//! or picking a machine, checks them afresh; the refresh beside the title
//! checks again.
//!
//! Where Rho deletes worktrees one by one, each row that can be deleted has
//! a checkbox and Delete…, whose dialog says what that would lose
//! ([`words`]). Folders that are no longer worktrees have a section of
//! their own.
//!
//! Every machine's Rho keeps its own worktrees: the page shows those of
//! the machine picked for all of Settings.

mod folder_row;
mod words;

use std::{collections::BTreeSet, path::Path};

use crate::settings_view::{Destination, Section};
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    setting::SettingItem,
    Disableable as _, IconName, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, Context, Div, Entity, ParentElement as _, SharedString, Styled as _, Subscription,
    WeakEntity, Window,
};
use rho_ui_core::{ReportedWorktree, WorktreeContents, WorktreeFolder, WorktreeVerdict};

use super::{
    described, machine_picker, narrow::Front, nothing, status_field, unreachable_section, Mark,
    SettingsView, WORKTREES_PAGE,
};
use crate::{
    confirm,
    design::{problem_line, space, TOOL},
    machines::{MachineId, Machines, SessionKey},
    repo::folder_name,
    sidebar::SidebarView,
    time,
    words::counted,
    worktrees::{ChangedSince, Confirmed, Deletable, Listing, Pass, Rows, Worktrees},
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
        let mut page = Destination::new("Worktrees", Lucide::FolderGit2);
        let scope = machine_picker(machines, &machine, view.clone());
        if let Some(status) = unreachable_section(machines, &machine) {
            return page.tools(scope).group(status);
        }
        let state = self.worktrees.worktrees.read(cx);
        let running = state.running(&machine);
        let refresh = refresh_button(&self.worktrees.worktrees, &machine, running);
        let (worktrees, shown) = (self.worktrees.worktrees.clone(), machine.clone());
        let sizes_due = state.sizes_due(&machine);
        page = page.tools(move |window, cx| {
            // Settings builds every page and draws the one on screen, which is
            // when its sizes are worth reading every file for.
            if sizes_due {
                let (worktrees, machine) = (worktrees.clone(), shown.clone());
                window.defer(cx, move |_, cx| {
                    worktrees.update(cx, |worktrees, cx| worktrees.measure(&machine, cx));
                });
            }
            scope(window, cx).child(refresh(window, cx))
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
                rows,
                pruned: removed,
            }) => {
                (sections, merged) = match rows {
                    Rows::Reports(reports) => (
                        self.report_sections(&machine, reports, cx),
                        count_merged(reports.iter().map(|worktree| &worktree.verdict)),
                    ),
                    Rows::Folders(folders) => (
                        self.folder_sections(&machine, folders, running, cx),
                        count_merged(folders.iter().filter_map(verdict)),
                    ),
                };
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

    /// `reports` by project, those that need the user first.
    fn report_sections(
        &self,
        machine: &MachineId,
        reports: &[ReportedWorktree],
        cx: &App,
    ) -> Vec<Section> {
        let sidebar = self.worktrees.sidebar.read(cx);
        let title = |worktree: &ReportedWorktree| {
            let key = SessionKey::new(machine.clone(), worktree.session.clone()?);
            sidebar.session_title(&key)
        };
        let mut projects = Vec::new();
        for report in reports {
            add_to_project(&mut projects, &report.worktree.origin, report);
        }
        projects
            .into_iter()
            .map(|(project, mut worktrees)| {
                worktrees.sort_by_key(|worktree| describe(&worktree.verdict).0);
                Section::named(folder_name(project)).items(
                    worktrees
                        .into_iter()
                        .map(|worktree| worktree_item(worktree, title(worktree))),
                )
            })
            .collect()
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
            && self.panel.read(cx).selected_index().page_ix == WORKTREES_PAGE;
        if !on_page || self.machine(cx) != changed.machine || confirm::open_dialogs(cx) > 1 {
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

/// How many of `verdicts` have a prune remove their worktree.
fn count_merged<'a>(verdicts: impl Iterator<Item = &'a WorktreeVerdict>) -> usize {
    verdicts
        .filter(|verdict| matches!(verdict, WorktreeVerdict::Merged { .. }))
        .count()
}

/// What a prune would do with `folder`, if it is a worktree.
fn verdict(folder: &WorktreeFolder) -> Option<&WorktreeVerdict> {
    match &folder.contents {
        WorktreeContents::Worktree { verdict, .. } => Some(verdict),
        _ => None,
    }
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
            .ghost()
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
        Button::new("worktrees-remove")
            .outline()
            .with_size(TOOL)
            .label(format!("Remove {} merged", self.merged))
            .loading(self.running == Some(Pass::Prune))
            .disabled(self.running.is_some())
            .on_click(move |click, _, cx| {
                // The second click of a double-click on Clear, which lay
                // here: nobody asked to remove anything.
                if click.click_count() > 1 {
                    return;
                }
                worktrees.update(cx, |worktrees, cx| worktrees.prune(&machine, cx));
            })
    }
}

/// Checks `machine`'s worktrees again; it spins while a check runs.
fn refresh_button(
    worktrees: &Entity<Worktrees>,
    machine: &MachineId,
    running: Option<Pass>,
) -> impl Fn(&mut Window, &mut App) -> Button + 'static {
    let (worktrees, machine) = (worktrees.clone(), machine.clone());
    move |_, _| {
        let (worktrees, machine) = (worktrees.clone(), machine.clone());
        // Small, as Kit's own Reset in the page's header is.
        Button::new("worktrees-refresh")
            .ghost()
            .small()
            .icon(IconName::RotateCw)
            .accessibility_label("Refresh")
            .tooltip("Refresh")
            .loading(running == Some(Pass::Check))
            .disabled(running.is_some())
            .on_click(move |_, _, cx| {
                worktrees.update(cx, |worktrees, cx| worktrees.refresh(&machine, cx));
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

/// How much a worktree's verdict asks of the user, most first: a project
/// lists those that need them at its top.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Concern {
    /// Rho could not check or remove it.
    Failed,
    /// It holds work no commit has.
    Dirty,
    /// Its branch has work to merge.
    Unmerged,
    /// Its session is using it.
    InUse,
    /// Kept for a reason this version of rho-ui doesn't know.
    Other,
    /// A prune removes it.
    Removable,
}

impl Concern {
    fn mark(self) -> Mark {
        match self {
            Self::Failed => Mark::Bad,
            Self::Dirty => Mark::Warn,
            Self::Unmerged => Mark::On,
            Self::InUse | Self::Other | Self::Removable => Mark::Off,
        }
    }
}

/// What `verdict` asks of the user, how the page says it, and the error
/// if it failed.
fn describe(verdict: &WorktreeVerdict) -> (Concern, String, Option<String>) {
    match verdict {
        WorktreeVerdict::Failed { error } => (
            Concern::Failed,
            "Check failed".to_owned(),
            Some(error.clone()),
        ),
        WorktreeVerdict::Dirty => (Concern::Dirty, "Uncommitted changes".to_owned(), None),
        WorktreeVerdict::Unmerged { base } => {
            (Concern::Unmerged, format!("Not merged into {base}"), None)
        }
        WorktreeVerdict::InUse => (Concern::InUse, "In use".to_owned(), None),
        WorktreeVerdict::Occupied => (Concern::InUse, "In use by a process".to_owned(), None),
        WorktreeVerdict::Recent => (Concern::InUse, "Used in the last day".to_owned(), None),
        WorktreeVerdict::Locked => (Concern::Other, "Locked".to_owned(), None),
        WorktreeVerdict::Merged { base } => {
            (Concern::Removable, format!("Merged into {base}"), None)
        }
        _ => (Concern::Other, "Kept".to_owned(), None),
    }
}

/// One worktree, named by its session's `title` when it has one, else its
/// branch, with what a prune does with it. No dialog says more of it, so the
/// row says all there is. Its branch and path find it in the page's search.
fn worktree_item(worktree: &ReportedWorktree, title: Option<SharedString>) -> SettingItem {
    let branch = &worktree.worktree.branch;
    let (concern, verdict, error) = describe(&worktree.verdict);
    let facts: Vec<&str> = (title.is_some().then_some(branch.as_str()).into_iter())
        .chain(worktree.stale.then_some("Untouched for 14 days"))
        .collect();
    let facts = (!facts.is_empty()).then(|| facts.join(" · "));
    let lines: Vec<String> = error.into_iter().chain(facts).collect();
    let description = (!lines.is_empty()).then(|| lines.join("\n"));
    let title = title.unwrap_or_else(|| branch.clone().into());
    // A worktree's path is unique on its machine; its branch need not be.
    let id = SharedString::from(format!("worktree-{}", worktree.worktree.path.display()));
    let label = format!("{title}: {verdict}");

    let keywords = [
        SharedString::from(branch.clone()),
        SharedString::from(verdict.clone()),
        SharedString::from(worktree.worktree.path.display().to_string()),
    ];
    let field = status_field(id, label, concern.mark(), verdict);
    described(
        SettingItem::new(title, field).keywords(keywords),
        description,
    )
}
