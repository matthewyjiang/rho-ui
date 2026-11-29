//! The folder chooser's list of the folder shown's subfolders: what it
//! shows for each, and in place of them while they can't be listed.

use std::path::{Path, PathBuf};

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::Button,
    h_flex,
    kbd::Kbd,
    list::{ListDelegate, ListItem, ListState},
    tag::Tag,
    ActiveTheme as _, Disableable as _, Icon, IconName, IndexPath, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, rems, AnyElement, App, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, WeakEntity, Window,
};

use super::{
    message, row_item, Choose, Contents, FolderChooser, Mark, Up, ADDED_REMS, BRANCH_REMS, CONTEXT,
};
use crate::{
    folders::{self, PathStyle, Subfolder},
    repo,
};

/// The folder shown's subfolders that match what is typed, for Kit's list.
pub(super) struct FolderList {
    pub(super) chooser: WeakEntity<FolderChooser>,
    pub(super) style: PathStyle,
    pub(super) folder: PathBuf,
    pub(super) contents: Contents,
    /// The name typed after the folder in the path bar.
    pub(super) filter: String,
    /// The subfolders shown: their indexes in [`Contents::Listed`].
    pub(super) rows: Vec<usize>,
    /// The selected row, which [`ListState`] keeps; mirrored here for its
    /// outline.
    pub(super) selected: Option<IndexPath>,
    /// The machine's projects' folders, which show as added.
    pub(super) projects: Vec<PathBuf>,
}

impl FolderList {
    pub(super) fn refilter(&mut self) {
        self.rows = match &self.contents {
            Contents::Away { .. } | Contents::Reading { .. } | Contents::Unread { .. } => {
                Vec::new()
            }
            Contents::Listed(listing) => listing
                .subfolders
                .iter()
                .enumerate()
                .filter(|(_, subfolder)| folders::matches_prefix(&subfolder.name, &self.filter))
                .map(|(ix, _)| ix)
                .collect(),
        };
    }

    /// The subfolders that match what is typed.
    pub(super) fn matches(&self) -> impl Iterator<Item = &Subfolder> {
        self.rows.iter().filter_map(|&ix| self.subfolder(ix))
    }

    fn subfolder(&self, ix: usize) -> Option<&Subfolder> {
        match &self.contents {
            Contents::Listed(listing) => listing.subfolders.get(ix),
            _ => None,
        }
    }

    /// How many rows are folders, which can be selected.
    pub(super) fn folder_rows(&self) -> usize {
        self.rows.len()
    }

    /// How many folders the one shown holds, and how many of them match
    /// what is typed; `None` until it is listed.
    pub(super) fn count(&self) -> Option<String> {
        let Contents::Listed(listing) = &self.contents else {
            return None;
        };
        let hidden = listing
            .subfolders
            .iter()
            .filter(|subfolder| subfolder.name.as_encoded_bytes().starts_with(b"."))
            .count();
        let shown = listing.subfolders.len() - hidden;
        let folders = |n: usize| {
            if n == 1 {
                "1 folder".to_owned()
            } else {
                format!("{n} folders")
            }
        };
        let matched = self.rows.len();
        Some(if self.filter.starts_with('.') {
            format!("{matched} of {hidden} hidden")
        } else if !self.filter.is_empty() {
            format!("{matched} of {}", folders(shown))
        } else if shown + hidden == 0 {
            "No folders".to_owned()
        } else if hidden == 0 {
            folders(shown)
        } else {
            format!("{} · {hidden} hidden", folders(shown))
        })
    }

    /// The first folder, which a name typed selects so Enter opens it.
    pub(super) fn first_match(&self) -> Option<IndexPath> {
        (!self.filter.is_empty() && self.folder_rows() > 0).then(IndexPath::default)
    }

    /// The row of the subfolder at `path`, if it is shown.
    pub(super) fn row_of(&self, path: &Path) -> Option<IndexPath> {
        (0..self.rows.len())
            .find(|&row| self.path_at(row).as_deref() == Some(path))
            .map(IndexPath::new)
    }

    pub(super) fn path_at(&self, row: usize) -> Option<PathBuf> {
        let subfolder = self.subfolder(*self.rows.get(row)?)?;
        Some(self.style.join(&self.folder, &subfolder.name))
    }

    /// Whether the subfolder `name` is a project already, by its path or
    /// its resolved one, as projects are kept.
    fn added(&self, path: &Path, name: &std::ffi::OsStr) -> bool {
        let real = match &self.contents {
            Contents::Listed(listing) => listing
                .real
                .as_ref()
                .map(|real| self.style.join(real, name)),
            Contents::Away { .. } | Contents::Reading { .. } | Contents::Unread { .. } => None,
        };
        self.projects
            .iter()
            .any(|project| project == path || Some(project) == real.as_ref())
    }
}

impl ListDelegate for FolderList {
    type Item = ListItem;

    fn items_count(&self, _: usize, _: &App) -> usize {
        self.rows.len()
    }

    fn render_item(
        &mut self,
        ix: IndexPath,
        _: &mut Window,
        cx: &mut Context<'_, ListState<Self>>,
    ) -> Option<ListItem> {
        let subfolder = self.subfolder(*self.rows.get(ix.row)?)?;
        let theme = cx.theme();
        let path = self.style.join(&self.folder, &subfolder.name);
        let name = subfolder.name.to_string_lossy().into_owned();
        let head = subfolder.git.as_ref().and_then(|git| match &git.head {
            Some(repo::Head::Branch(branch)) => Some(branch.clone()),
            Some(repo::Head::Detached(commit)) => Some(commit.clone()),
            None => None,
        });
        let added = self.added(&path, &subfolder.name);
        let icon = if subfolder.git.is_some() {
            Icon::new(Lucide::FolderGit2)
        } else {
            Icon::new(IconName::Folder)
        };
        // The row read out: its name, then its badges.
        let git = subfolder.git.is_some().then(|| {
            head.as_ref()
                .map_or_else(|| "git".to_owned(), |head| format!("git · {head}"))
        });
        let label = [
            Some(name.as_str()),
            added.then_some("added"),
            git.as_deref(),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(", ");
        let selected = self.selected.is_some_and(|selected| selected.eq_row(ix));
        let chooser = self.chooser.clone();
        Some(
            row_item(
                SharedString::from(format!("folder-row:{}", path.display())),
                cx,
            )
            .when(selected, |item| item.border_color(theme.selection))
            .accessibility_label(label)
            // One click selects, as the keyboard does; two go in. Kit's
            // list would take one as Enter. It gives the keyboard back to
            // the path bar here as well as on the list's focus, which
            // headless UI tests don't get.
            .on_click(move |event, window, cx| {
                cx.stop_propagation();
                let _ = chooser.update(cx, |this, cx| {
                    if event.click_count() > 1 {
                        this.visit(path.clone(), "", window, cx);
                        return;
                    }
                    this.list.update(cx, |list, cx| {
                        list.set_selected_index(Some(ix), window, cx);
                        cx.notify();
                    });
                    this.path.update(cx, |path, cx| path.focus(window, cx));
                    cx.notify();
                });
            })
            .child(
                // Two trailing lanes, the branch and Added, so rows
                // with and without them line up.
                h_flex()
                    .gap_2()
                    .min_w_0()
                    .child(icon.small().text_color(theme.muted_foreground))
                    .child(div().flex_1().min_w_0().truncate().child(name))
                    .children(head.map(|head| {
                        h_flex()
                            .gap_1()
                            .min_w_0()
                            .max_w(rems(BRANCH_REMS))
                            .text_xs()
                            .font_family(theme.mono_font_family.clone())
                            .text_color(theme.muted_foreground)
                            .child(Icon::new(Lucide::GitBranch).xsmall())
                            .child(div().min_w_0().truncate().child(head))
                    }))
                    .child(
                        h_flex()
                            .w(rems(ADDED_REMS))
                            .flex_shrink_0()
                            .justify_end()
                            .children(added.then(|| Tag::secondary().small().child("Added"))),
                    ),
            ),
        )
    }

    fn render_empty(
        &mut self,
        window: &mut Window,
        cx: &mut Context<'_, ListState<Self>>,
    ) -> impl IntoElement {
        let name = repo::folder_name(&self.folder);
        let none: Option<AnyElement> = None;
        match &self.contents {
            Contents::Away { .. } | Contents::Reading { .. } => {
                message(Mark::Busy, format!("Reading {name}…"), none, None, cx).into_any_element()
            }
            Contents::Unread { title, why } => {
                let chooser = self.chooser.clone();
                let up = self.style.parent(&self.folder).is_some();
                message(
                    Mark::Error(Lucide::CircleAlert),
                    title.clone(),
                    Some(why.clone()),
                    Some(
                        Button::new("folder-go-up")
                            .outline()
                            .small()
                            .icon(IconName::ArrowUp)
                            .label("Go up")
                            .disabled(!up)
                            .tooltip_with_action("Go up", &Up, Some(CONTEXT))
                            .on_click(move |_, window, cx| {
                                let _ = chooser.update(cx, |this, cx| this.up(window, cx));
                            })
                            .into_any_element(),
                    ),
                    cx,
                )
                .id("folder-unread")
                .test_support()
                .aria_label(why.clone())
                .into_any_element()
            }
            Contents::Listed(_) if self.filter.is_empty() => message(
                Mark::Note(Lucide::FolderOpen),
                format!("No folders in {name}"),
                Some(
                    h_flex()
                        .gap_1()
                        .children(Kbd::binding_for_action(&Choose, Some(CONTEXT), window))
                        .child("adds this folder"),
                ),
                None,
                cx,
            )
            .into_any_element(),
            Contents::Listed(_) => message(
                Mark::Note(Lucide::SearchX),
                format!("No folder starts with “{}”", self.filter),
                Some(
                    h_flex()
                        .gap_1()
                        .child(Kbd::new(
                            gpui_kit::Keystroke::parse("backspace").expect("a key"),
                        ))
                        .child("to show them all"),
                ),
                None,
                cx,
            )
            .into_any_element(),
        }
    }

    fn set_selected_index(
        &mut self,
        ix: Option<IndexPath>,
        _: &mut Window,
        _: &mut Context<'_, ListState<Self>>,
    ) {
        self.selected = ix;
    }
}
