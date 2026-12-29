//! The list of changed files, for Kit's list, which draws only the rows in
//! sight: there can be thousands. A file is one row: its name, its folder,
//! the lines it adds and removes, and a letter if it was added, deleted or
//! renamed. Of several repositories, each has its name over its files. The
//! files whose changes aren't shown come last, as they can outnumber the
//! others.
//!
//! Every row is as tall, as Kit's list has it, a repository's too.

use std::collections::HashMap;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{
    diff::{DiffFile, DiffFileStatus},
    h_flex,
    list::{ListDelegate, ListItem, ListState},
    tooltip::Tooltip,
    ActiveTheme as _, Icon, IndexPath, Sizable as _, StyledExt as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, rems, App, Context, Div, FocusHandle, Hsla, InteractiveElement as _, ParentElement as _,
    Pixels, Rems, Role, SharedString, StatefulInteractiveElement as _, Styled as _, WeakEntity,
    Window,
};
use rho_ui_core::LeftOutFile;

use super::ChangedFiles;
use crate::{
    design::{space, tabular, touch_size},
    right_panel::diff::{split, status_word, Group},
};

/// How tall a row is, but on a phone's page, where it fits a finger.
const ROW: Rems = rems(1.75);

/// How tall a row is in `window`.
pub(super) fn row_height(window: &Window) -> Pixels {
    touch_size(ROW, window)
}

/// The folder and the name of the file at `path`.
fn parts(path: &str) -> (&str, &str) {
    path.rsplit_once('/').unwrap_or(("", path))
}

/// A changed file.
#[derive(Clone, Debug)]
struct File {
    /// What the diff calls it ([`split`]).
    key: SharedString,
    /// The path it was renamed or copied from.
    was: Option<SharedString>,
    status: DiffFileStatus,
    added: usize,
    deleted: usize,
    /// Whether the diff has it.
    is_shown: bool,
}

impl File {
    fn of(file: &DiffFile) -> Self {
        let was = file.original_path().filter(|was| *was != file.path());
        Self {
            key: file.path().clone(),
            was: was.filter(|_| file.modified_path().is_some()).cloned(),
            status: file.status(),
            added: file.additions(),
            deleted: file.deletions(),
            is_shown: true,
        }
    }

    fn left_out(file: &LeftOutFile) -> Self {
        let count = |count: u64| usize::try_from(count).unwrap_or(usize::MAX);
        Self {
            key: file.path.clone().into(),
            was: None,
            status: DiffFileStatus::Modified,
            added: count(file.additions),
            deleted: count(file.deletions),
            is_shown: false,
        }
    }

    /// Its path, with its repository's name where the diff says it, after the
    /// one it had before.
    fn whole(&self) -> String {
        let path = match split(&self.key) {
            (Some(group), path) => format!("{group}/{path}"),
            (None, path) => path.to_owned(),
        };
        match &self.was {
            Some(was) => format!("{} → {path}", split(was).1),
            None => path,
        }
    }
}

#[derive(Clone, Debug)]
enum Row {
    /// The repository the files after it are in.
    Repository(SharedString),
    File(File),
}

impl Row {
    fn file(&self) -> Option<&File> {
        match self {
            Self::File(file) => Some(file),
            Self::Repository(_) => None,
        }
    }
}

/// The rows, in the order the diff has the files.
#[derive(Debug, Default)]
pub(super) struct Rows {
    all: Vec<Row>,
    /// How many of them are files.
    files: usize,
    /// The most lines a file adds and removes, which its column has room for.
    most: (usize, usize),
    /// Whether any file has a letter.
    has_letters: bool,
}

impl Rows {
    pub(super) fn of(groups: &[Group], left_out: &[LeftOutFile]) -> Self {
        let mut rows = Vec::new();
        for group in groups.iter().filter(|group| !group.files.is_empty()) {
            rows.extend(group.name.clone().map(Row::Repository));
            for file in &group.files {
                let file = File::of(file);
                match rows.last_mut() {
                    // One that turned into a link, or that git no longer
                    // tracks but is still there: git has it twice.
                    Some(Row::File(same)) if same.key == file.key => {
                        same.status = DiffFileStatus::Modified;
                        same.added += file.added;
                        same.deleted += file.deleted;
                    }
                    _ => rows.push(Row::File(file)),
                }
            }
        }
        rows.extend(left_out.iter().map(|file| Row::File(File::left_out(file))));
        let files = || rows.iter().filter_map(Row::file);
        Self {
            most: files().fold((0, 0), |(added, deleted), file| {
                (added.max(file.added), deleted.max(file.deleted))
            }),
            has_letters: files().any(|file| status_word(file.status).is_some()),
            files: files().count(),
            all: rows,
        }
    }

    pub(super) fn len(&self) -> usize {
        self.all.len()
    }

    /// How many files there are.
    pub(super) fn files(&self) -> usize {
        self.files
    }

    /// Whether no file is before the one at `ix`.
    pub(super) fn is_first(&self, ix: IndexPath) -> bool {
        self.all.iter().take(ix.row).all(|row| row.file().is_none())
    }

    /// The row of the file the diff calls `key`, or of the first in the
    /// repository of that name.
    fn position(&self, key: &str) -> Option<usize> {
        let at = self.all.iter().position(|row| match row {
            Row::File(file) => file.is_shown && file.key == key,
            Row::Repository(name) => name == key,
        })?;
        match self.all[at] {
            Row::File(_) => Some(at),
            Row::Repository(_) => Some(at + 1),
        }
    }
}

/// The files, for Kit's list.
pub(super) struct FileList {
    owner: WeakEntity<ChangedFiles>,
    rows: Rows,
    selected: Option<IndexPath>,
    /// The list's own, which has the keyboard whichever row is selected.
    focus: Option<FocusHandle>,
}

impl FileList {
    pub(super) fn new(owner: WeakEntity<ChangedFiles>) -> Self {
        Self {
            owner,
            rows: Rows::default(),
            selected: None,
            focus: None,
        }
    }

    pub(super) fn set_focus(&mut self, focus: FocusHandle) {
        self.focus = Some(focus);
    }

    pub(super) fn rows(&self) -> &Rows {
        &self.rows
    }

    /// Has the list show `rows`. Says where the first file from row `top` on
    /// that is still there was, and where it is.
    pub(super) fn replace(&mut self, rows: Rows, top: usize) -> Option<(usize, usize)> {
        let old = std::mem::replace(&mut self.rows, rows);
        let files = |rows: &'_ Rows| -> Vec<(usize, SharedString)> {
            let rows = rows.all.iter().enumerate();
            rows.filter_map(|(at, row)| Some((at, row.file()?.key.clone())))
                .collect()
        };
        let now = files(&self.rows).into_iter().map(|(at, key)| (key, at));
        let now: HashMap<SharedString, usize> = now.collect();
        let mut was = files(&old).into_iter().filter(|(at, _)| *at >= top);
        was.find_map(|(was, key)| Some((was, *now.get(&key)?)))
    }

    /// Where the file the diff calls `key` is, if it has it, or the first in
    /// the repository of that name.
    pub(super) fn row_of(&self, key: &str) -> Option<IndexPath> {
        self.rows.position(key).map(IndexPath::new)
    }

    /// What the diff calls the file selected.
    pub(super) fn selected(&self) -> Option<SharedString> {
        let row = self.rows.all.get(self.selected?.row)?;
        Some(row.file()?.key.clone())
    }

    /// The files listed, and whether the diff has each, for UI tests.
    #[cfg(test)]
    pub(super) fn listed(&self) -> Vec<(String, bool)> {
        let files = self.rows.all.iter().filter_map(Row::file);
        files
            .map(|file| (file.key.to_string(), file.is_shown))
            .collect()
    }
}

/// `count` after `sign`, at the right of a column as wide as the `most` a
/// row has there, or nothing where none has any.
fn count(sign: char, count: usize, most: usize, color: Hsla) -> Option<Div> {
    (most > 0).then(|| {
        div()
            .relative()
            .text_color(color)
            // Unseen: it makes the column as wide in any font.
            .child(div().invisible().child(format!("{sign}{most}")))
            .when(count > 0, |this| {
                let count = format!("{sign}{count}");
                this.child(div().absolute().top_0().right_0().child(count))
            })
    })
}

/// The heading over the files of the repository `name`.
fn repository(name: SharedString, cx: &App) -> ListItem {
    let id = SharedString::from(format!("changed-files-of-{name}"));
    ListItem::new(id)
        .separator()
        .accessibility_label(name.clone())
        .role(Role::Heading)
        .child(
            h_flex()
                .min_w_0()
                .gap(space::PART)
                // As the heading over its files in the diff.
                .text_color(cx.theme().foreground)
                .font_semibold()
                .child(Icon::new(Lucide::FolderGit2).small())
                .child(div().min_w_0().truncate().text_ellipsis_start().child(name)),
        )
}

impl ListDelegate for FileList {
    type Item = ListItem;

    fn items_count(&self, _: usize, _: &App) -> usize {
        self.rows.len()
    }

    fn is_item_disabled(&self, ix: IndexPath, _: &App) -> bool {
        let file = self.rows.all.get(ix.row).and_then(Row::file);
        file.is_none_or(|file| !file.is_shown)
    }

    fn render_item(
        &mut self,
        ix: IndexPath,
        window: &mut Window,
        cx: &mut Context<'_, ListState<Self>>,
    ) -> Option<ListItem> {
        let theme = cx.theme();
        let row = match self.rows.all.get(ix.row)? {
            Row::Repository(name) => repository(name.clone(), cx),
            Row::File(file) => {
                let has_keyboard = self.selected == Some(ix)
                    && window.last_input_was_keyboard()
                    && (self.focus.as_ref()).is_some_and(|focus| focus.is_focused(window));
                self.file_row(file, cx).when(has_keyboard, |row| {
                    // As on the app's other lists (`row_keys`): the
                    // background says which file the diff is at, too.
                    let (radius, ring) = (theme.radius, theme.ring);
                    row.suffix(move |_, _| {
                        let outline = div().absolute().inset_0().rounded(radius);
                        outline.border_1().border_color(ring)
                    })
                })
            }
        };
        Some(
            row.h(row_height(window))
                .py_0()
                .px_2()
                .text_sm()
                .rounded(theme.radius),
        )
    }

    fn set_selected_index(
        &mut self,
        ix: Option<IndexPath>,
        _: &mut Window,
        _: &mut Context<'_, ListState<Self>>,
    ) {
        self.selected = ix;
    }

    fn confirm(&mut self, _: bool, window: &mut Window, cx: &mut Context<'_, ListState<Self>>) {
        let Some(key) = self.selected() else {
            return;
        };
        let owner = self.owner.clone();
        window.defer(cx, move |window, cx| {
            let _ = owner.update(cx, |files, cx| files.pick(key, window, cx));
        });
    }

    fn cancel(&mut self, window: &mut Window, cx: &mut Context<'_, ListState<Self>>) {
        // With no diff there is nothing to go back to.
        if !self
            .rows
            .all
            .iter()
            .filter_map(Row::file)
            .any(|file| file.is_shown)
        {
            return;
        }
        // Else it would go on to shut the panel, over a narrow page.
        cx.stop_propagation();
        let owner = self.owner.clone();
        window.defer(cx, move |window, cx| {
            let _ = owner.update(cx, |files, cx| files.leave(window, cx));
        });
    }
}

impl FileList {
    fn file_row(&self, file: &File, cx: &App) -> ListItem {
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let (_, path) = split(&file.key);
        let (folder, name) = parts(path);
        let word = status_word(file.status);
        let color = match file.status {
            DiffFileStatus::Added => theme.green,
            DiffFileStatus::Deleted => theme.red,
            _ => theme.blue,
        };
        let whole = file.whole();
        let (added, deleted) = (file.added, file.deleted);
        let mut label = format!("{whole}, {added} added, {deleted} deleted");
        for word in word
            .into_iter()
            .chain((!file.is_shown).then_some("Not shown"))
        {
            label.push_str(", ");
            label.push_str(word);
        }
        let within = div()
            .min_w_0()
            .truncate()
            // Folders differ at their end.
            .text_ellipsis_start()
            .text_xs()
            .text_color(muted)
            .child(folder.to_owned());
        let names = h_flex()
            .id("names")
            .flex_1()
            .min_w_0()
            .gap(space::SIBLING)
            .tooltip(crate::tooltip::unless_menu(move || {
                Tooltip::new(whole.clone())
            }))
            .child(
                div()
                    // The folder gives way first.
                    .flex_shrink_0()
                    .max_w_full()
                    .truncate()
                    .text_ellipsis_start()
                    .when(file.status == DiffFileStatus::Deleted, |this| {
                        this.line_through().text_color(muted)
                    })
                    .child(name.to_owned()),
            )
            .child(within);
        let (most_added, most_deleted) = self.rows.most;
        let counts = h_flex()
            .flex_shrink_0()
            .gap(space::SIBLING)
            .text_xs()
            .font_features(tabular())
            .children(count('+', added, most_added, theme.green))
            .children(count('−', deleted, most_deleted, theme.red))
            .when(self.rows.has_letters, |this| {
                let letter = word.and_then(|word| word.get(..1));
                // As wide as any letter: 12 px, the size of the text.
                let column = div().w_3().text_center().text_color(color);
                this.child(column.children(letter))
            });
        ListItem::new(SharedString::from(format!("changed-file-{}", file.key)))
            .disabled(!file.is_shown)
            .accessibility_label(label)
            .child(
                h_flex()
                    .min_w_0()
                    .gap(space::SIBLING)
                    .child(names)
                    .child(counts),
            )
    }
}
