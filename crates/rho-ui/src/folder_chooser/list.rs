//! The folder chooser's list of the folder shown's subfolders: what it
//! shows for each, and in place of them while they can't be listed.

use std::path::{Path, PathBuf};

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::Button,
    h_flex,
    list::{ListDelegate, ListItem, ListState},
    spinner::Spinner,
    tag::Tag,
    v_flex, ActiveTheme as _, Disableable as _, Icon, IconName, IndexPath, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, rems, AnyElement, App, Context, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, WeakEntity,
    Window,
};

use super::{row_item, FolderChooser, Up, CONTEXT, ROW_REMS};
use crate::design::TOOL;
use crate::{
    design::Pill as _,
    folders::{self, PathStyle, Subfolder},
    repo,
};

/// The widest a branch name shows before it truncates: the mockup's
/// 168 px.
const BRANCH_REMS: f32 = 10.5;
/// The lane of the Added tag, kept on rows without one so the branch
/// names line up: the mockup's 52 px. The tag, a pill, measures 50.5 px
/// in the default font.
const ADDED_REMS: f32 = 3.25;

/// What the folder shown holds, as far as it is read.
pub(super) enum Contents {
    /// Its machine isn't connected, exactly while
    /// [`FolderChooser::away_note`] says why: the machines observer keeps
    /// it so. It is read once the machine is, selecting `keep` again, the
    /// subfolder selected when the connection went.
    Away {
        keep: Option<PathBuf>,
    },
    /// Being read, to select `keep` once listed.
    Reading {
        keep: Option<PathBuf>,
    },
    Listed(folders::Listing),
    /// It, or its machine, couldn't be read: what couldn't, and why.
    Unread {
        title: SharedString,
        why: SharedString,
    },
}

/// The folder shown's subfolders that match what is typed, for Kit's list.
/// Its rows follow the folder, what it holds and what is typed, which
/// only its setters change.
pub(super) struct FolderList {
    chooser: WeakEntity<FolderChooser>,
    style: PathStyle,
    home: Option<PathBuf>,
    folder: PathBuf,
    contents: Contents,
    /// The name typed after the folder in the path bar.
    filter: String,
    /// The subfolders shown: their indexes in [`Contents::Listed`].
    rows: Vec<usize>,
    /// The selected row, which [`ListState`] keeps; mirrored here for its
    /// outline, as a row can't read the list it is drawn in. Every change
    /// of Kit's selection reaches [`ListDelegate::set_selected_index`].
    selected: Option<IndexPath>,
    /// The machine's projects' folders, which show as added.
    projects: Vec<PathBuf>,
}

impl FolderList {
    /// The list of `folder` on a machine of `style`, before it is read.
    pub(super) fn new(
        chooser: WeakEntity<FolderChooser>,
        style: PathStyle,
        home: Option<PathBuf>,
        folder: PathBuf,
        projects: Vec<PathBuf>,
    ) -> Self {
        Self {
            chooser,
            style,
            home,
            folder,
            contents: Contents::Reading { keep: None },
            filter: String::new(),
            rows: Vec::new(),
            selected: None,
            projects,
        }
    }

    pub(super) fn folder(&self) -> &Path {
        &self.folder
    }

    pub(super) fn contents(&self) -> &Contents {
        &self.contents
    }

    pub(super) fn filter(&self) -> &str {
        &self.filter
    }

    /// Shows `folder` with `filter` typed after it, to be read.
    pub(super) fn set_folder(&mut self, folder: PathBuf, filter: &str) {
        self.folder = folder;
        filter.clone_into(&mut self.filter);
        self.set_contents(Contents::Reading { keep: None });
    }

    pub(super) fn set_contents(&mut self, contents: Contents) {
        self.contents = contents;
        self.refilter();
    }

    pub(super) fn set_filter(&mut self, filter: String) {
        self.filter = filter;
        self.refilter();
    }

    /// `path`'s name as the path bar shows it: home as "~".
    pub(super) fn name(&self, path: &Path) -> String {
        self.style
            .crumbs(path, self.home.as_deref())
            .pop()
            .map_or_else(String::new, |(name, _)| name)
    }

    fn refilter(&mut self) {
        // A pasted path's line break comes as a space, which only the
        // folders' names can say is part of it: it isn't when none goes on
        // with it, or when one is just what comes before it.
        if let Contents::Listed(listing) = &self.contents {
            let is_name = |typed: &str| {
                let mut names = listing.subfolders.iter().map(|s| &s.name);
                names.any(|name| folders::matches_name(name, typed))
            };
            let typed = self.filter.trim_end();
            if self.matching().is_empty() || (is_name(typed) && !is_name(&self.filter)) {
                let typed = typed.len();
                self.filter.truncate(typed);
            }
        }
        self.rows = self.matching();
    }

    /// The listing's subfolders whose names start with what is typed.
    fn matching(&self) -> Vec<usize> {
        match &self.contents {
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
        }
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

    /// How many folders the list shows.
    pub(super) fn folder_rows(&self) -> usize {
        self.rows.len()
    }

    /// Whether the folder shown holds hidden folders and nothing is typed,
    /// as the count then says.
    pub(super) fn hides_folders(&self) -> bool {
        self.filter.is_empty()
            && matches!(&self.contents, Contents::Listed(listing)
                if listing.subfolders.iter().any(|s| folders::is_hidden(&s.name)))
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
            .filter(|s| folders::is_hidden(&s.name))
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
                    .child(
                        icon.small()
                            .flex_shrink_0()
                            .text_color(theme.muted_foreground),
                    )
                    .child(div().flex_1().min_w_0().truncate().child(name))
                    .children(head.map(|head| {
                        h_flex()
                            .gap_1()
                            .min_w_0()
                            .max_w(rems(BRANCH_REMS))
                            .text_xs()
                            .font_family(theme.mono_font_family.clone())
                            .text_color(theme.muted_foreground)
                            .child(Icon::new(Lucide::GitBranch).xsmall().flex_shrink_0())
                            .child(div().min_w_0().truncate().child(head))
                    }))
                    .child(
                        h_flex()
                            .w(rems(ADDED_REMS))
                            .flex_shrink_0()
                            .justify_end()
                            .children(added.then(|| Tag::secondary().pill(theme).child("Added"))),
                    ),
            ),
        )
    }

    fn render_empty(
        &mut self,
        _: &mut Window,
        cx: &mut Context<'_, ListState<Self>>,
    ) -> impl IntoElement {
        let name = self.name(&self.folder);
        match &self.contents {
            Contents::Away { .. } => self.chooser.upgrade().map_or_else(
                || div().into_any_element(),
                |chooser| chooser.read(cx).render_away(cx).into_any_element(),
            ),
            Contents::Reading { .. } => {
                message(Mark::Busy, format!("Reading {name}…"), None, None, cx).into_any_element()
            }
            Contents::Unread { title, why } => {
                let chooser = self.chooser.clone();
                let up = self.style.parent(&self.folder).is_some();
                message(
                    Mark::Error(Lucide::CircleAlert),
                    title.clone(),
                    Some(why.clone().into_any_element()),
                    Some(
                        Button::new("folder-go-up")
                            .outline()
                            .with_size(TOOL)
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
                .aria_label(SharedString::from(format!("{title}: {why}")))
                .into_any_element()
            }
            Contents::Listed(_) if self.filter.is_empty() => message(
                Mark::Note(Lucide::FolderOpen),
                format!("No folders in {name}"),
                None,
                None,
                cx,
            )
            .into_any_element(),
            Contents::Listed(_) => message(
                Mark::Note(Lucide::SearchX),
                format!("No folder starts with “{}”", self.filter),
                None,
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

/// What leads a [`message`].
#[derive(Clone, Copy)]
pub(super) enum Mark {
    /// Under way: a spinner.
    Busy,
    /// A state, in the muted color.
    Note(Lucide),
    /// What went wrong, in the danger color.
    Error(Lucide),
}

/// The folder list's message, in place of its rows: a mark, a line, its
/// detail, and an action, centered on the rows' room. Reading, an empty
/// folder, no match, an unreadable folder and an unreachable machine all
/// say themselves here.
pub(super) fn message(
    mark: Mark,
    title: impl Into<SharedString>,
    detail: Option<AnyElement>,
    action: Option<AnyElement>,
    cx: &App,
) -> gpui_kit::Div {
    let theme = cx.theme();
    let mark = match mark {
        Mark::Busy => Spinner::new().large().into_any_element(),
        Mark::Note(icon) => Icon::new(icon)
            .large()
            .text_color(theme.muted_foreground)
            .into_any_element(),
        Mark::Error(icon) => Icon::new(icon)
            .large()
            .text_color(theme.danger)
            .into_any_element(),
    };
    v_flex()
        .size_full()
        .items_center()
        .justify_center()
        .gap_1()
        // Up by the heading's height, to the middle of the whole column.
        .pb(rems(ROW_REMS))
        .px_6()
        .text_sm()
        .text_center()
        .child(div().mb_1().child(mark))
        .child(
            div()
                .max_w_full()
                .truncate()
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.foreground)
                .child(title.into()),
        )
        .children(detail.map(|detail| {
            div()
                .w_full()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(detail)
        }))
        .children(action.map(|action| div().mt_2().child(action)))
}
