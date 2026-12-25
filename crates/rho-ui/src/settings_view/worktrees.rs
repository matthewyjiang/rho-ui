//! The Worktrees page: the git worktrees the chosen machine's Rho added
//! for sessions, by project, each named by its session and saying what a
//! prune would do with it; and Remove, which prunes them as
//! `rho worktrees prune` does (see [`crate::worktrees`]). Opening Settings,
//! or picking a machine, checks them afresh; the refresh beside the title
//! checks again.
//!
//! Where Rho deletes worktrees one by one, each row that can be deleted has
//! a checkbox and Delete…, and [`words`] says what that would lose. Folders
//! that are no longer worktrees have a section of their own.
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
    setting::{SettingField, SettingItem},
    Disableable as _, IconName, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, Context, Entity, ParentElement as _, SharedString, Styled as _, Subscription, WeakEntity,
    Window,
};
use rho_ui_core::{ReportedWorktree, WorktreeContents, WorktreeFolder, WorktreeVerdict};

use super::{
    described, machine_picker, narrow::Front, status_field, unreachable_section, Mark,
    SettingsView, WORKTREES_PAGE,
};
use crate::{
    confirm,
    design::{problem_line, space},
    machines::{MachineId, Machines, SessionKey},
    repo::folder_name,
    sidebar::SidebarView,
    time,
    words::{counted, size},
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

/// The line heading the page: what was found or done, why a check
/// failed, and Remove when there is something to remove.
struct Summary {
    title: String,
    error: Option<String>,
    removable: bool,
}

/// What of the page's folders is ticked.
struct Ticked {
    folders: usize,
    /// What they take together, once every size is known.
    bytes: Option<u64>,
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
        page = page.tools(move |window, cx| scope(window, cx).child(refresh(window, cx)));
        let mut sections = Vec::new();
        let listing = state.listing(&machine);
        let is_reading = matches!(listing, Some(Listing::Unchecked) | None);
        let summary = match listing {
            Some(Listing::Unchecked) | None => Summary {
                title: "Checking worktrees…".to_owned(),
                error: None,
                removable: false,
            },
            Some(Listing::Failed(why)) => Summary {
                title: "Couldn't check worktrees".to_owned(),
                error: Some(why.to_string()),
                removable: false,
            },
            Some(Listing::Listed {
                rows,
                pruned: removed,
            }) => {
                let found = match rows {
                    Rows::Reports(reports) => {
                        sections = self.report_sections(&machine, reports, cx);
                        checked(reports.iter().map(|worktree| &worktree.verdict))
                    }
                    Rows::Folders(folders) => {
                        sections = self.folder_sections(&machine, folders, running, cx);
                        checked_folders(folders)
                    }
                };
                removed.map_or(found, pruned)
            }
        };
        let ticked = self.ticked(state.folders(&machine));
        let mut top = Section::new()
            .when(is_reading, Section::reading)
            .item(summary_item(
                summary,
                ticked,
                &self.worktrees.worktrees,
                &machine,
                running,
                view,
                cx,
            ));
        let kept: Vec<String> = state.kept(&machine).map(words::kept).collect();
        if !kept.is_empty() {
            let kept = SharedString::from(kept.join("\n"));
            let keywords = [kept.clone()];
            top = top.item(
                SettingItem::render(move |_, _, cx| {
                    problem_line("worktrees-kept", kept.clone(), cx)
                })
                .keywords(keywords),
            );
        }
        page.group(top).groups(sections)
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

    /// What is ticked of `folders`, if any is.
    fn ticked(&self, folders: &[WorktreeFolder]) -> Option<Ticked> {
        let ticked = &self.worktrees.ticked;
        let sizes: Vec<Option<u64>> = folders
            .iter()
            .filter(|folder| ticked.contains(&folder.name))
            .map(|folder| folder.bytes)
            .collect();
        (!sizes.is_empty()).then(|| Ticked {
            folders: sizes.len(),
            bytes: sizes.into_iter().sum(),
        })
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

/// The summary of a check that found worktrees with `verdicts`.
fn checked<'a>(verdicts: impl Iterator<Item = &'a WorktreeVerdict>) -> Summary {
    let (mut total, mut removable) = (0, 0);
    for verdict in verdicts {
        total += 1_u64;
        removable += u64::from(matches!(verdict, WorktreeVerdict::Merged { .. }));
    }
    let title = match (total, removable) {
        (0, _) => "No session worktrees".to_owned(),
        (_, 0) => "Nothing to remove".to_owned(),
        _ => format!(
            "{removable} of {} can be removed",
            counted(total, "worktree")
        ),
    };
    Summary {
        title,
        error: None,
        removable: removable > 0,
    }
}

/// [`checked`] for a daemon that also deletes the others, which "Nothing to
/// remove" would deny.
fn checked_folders(folders: &[WorktreeFolder]) -> Summary {
    let verdicts = folders.iter().filter_map(|folder| match &folder.contents {
        WorktreeContents::Worktree { verdict, .. } => Some(verdict),
        _ => None,
    });
    let summary = checked(verdicts.clone());
    if summary.removable || verdicts.count() == 0 {
        return summary;
    }
    Summary {
        title: "No merged worktrees".to_owned(),
        ..summary
    }
}

/// The summary of a prune that removed `removed` worktrees.
fn pruned(removed: usize) -> Summary {
    let title = match removed {
        0 => "Nothing was removed".to_owned(),
        1 => "Removed 1 worktree".to_owned(),
        n => format!("Removed {n} worktrees"),
    };
    Summary {
        title,
        error: None,
        removable: false,
    }
}

/// `summary`, with Remove when there is something to remove, and under what
/// is `ticked`, if anything is, with what unticks and deletes it.
fn summary_item(
    summary: Summary,
    ticked: Option<Ticked>,
    worktrees: &Entity<Worktrees>,
    machine: &MachineId,
    running: Option<Pass>,
    view: WeakEntity<SettingsView>,
    cx: &App,
) -> SettingItem {
    let (worktrees, machine) = (worktrees.clone(), machine.clone());
    let sizes_due = worktrees.read(cx).sizes_due(&machine);
    let removable = summary.removable;
    let selected = ticked.as_ref().map(|ticked| ticked.folders);
    let (title, description) = match ticked {
        Some(ticked) => (
            match ticked.bytes {
                Some(bytes) => format!("{} selected, {}", ticked.folders, size(bytes)),
                None => format!("{} selected", ticked.folders),
            },
            Some(summary.title),
        ),
        None => (summary.title, summary.error),
    };
    let field = SettingField::render(move |options, window, cx| {
        // Settings builds every page and draws the one on screen, which is
        // when its sizes are worth reading every file for.
        if sizes_due {
            let (worktrees, machine) = (worktrees.clone(), machine.clone());
            window.defer(cx, move |_, cx| {
                worktrees.update(cx, |worktrees, cx| worktrees.measure(&machine, cx));
            });
        }
        let (clear, delete) = (view.clone(), view.clone());
        let clear = selected.map(|_| {
            Button::new("worktrees-clear")
                .ghost()
                .with_size(options.size())
                .label("Clear")
                .on_click(move |_, _, cx| {
                    let _ = clear.update(cx, |this, cx| {
                        this.worktrees.clear_ticks();
                        cx.notify();
                    });
                })
        });
        let delete = selected.map(|count| {
            Button::new("worktrees-delete")
                .outline()
                .with_size(options.size())
                .label(format!("Delete {count}…"))
                .loading(running == Some(Pass::Delete))
                .disabled(running.is_some())
                .on_click(move |_, window, cx| {
                    let _ = delete.update(cx, |this, cx| {
                        let ticked = &this.worktrees.ticked;
                        this.ask_to_delete(|folder| ticked.contains(&folder.name), window, cx);
                    });
                })
        });
        let (worktrees, machine) = (worktrees.clone(), machine.clone());
        let remove = removable.then(|| {
            Button::new("worktrees-remove")
                .outline()
                .with_size(options.size())
                .label("Remove merged")
                .loading(running == Some(Pass::Prune))
                .disabled(running.is_some())
                .on_click(move |_, _, cx| {
                    worktrees.update(cx, |worktrees, cx| worktrees.prune(&machine, cx));
                })
        });
        h_flex()
            .gap(space::SIBLING)
            .children(clear)
            .children(delete)
            .children(remove)
    });
    described(
        SettingItem::new(title, field).keywords(["prune", "remove merged", "clean up", "delete"]),
        description,
    )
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
            .accessibility_label("Check again")
            .tooltip("Check again")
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
/// branch, with what a prune does with it. Its branch and path find it in
/// the page's search.
fn worktree_item(worktree: &ReportedWorktree, title: Option<SharedString>) -> SettingItem {
    let branch = &worktree.worktree.branch;
    let (concern, verdict, error) = describe(&worktree.verdict);
    let stale = worktree.stale.then(|| "Untouched for 14 days.".to_owned());
    let lines: Vec<String> = title
        .is_some()
        .then(|| branch.clone())
        .into_iter()
        .chain(stale)
        .chain(error)
        .collect();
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
