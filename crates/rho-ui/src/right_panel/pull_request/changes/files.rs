//! The files a pull request changes, by folder, in Kit's list, which draws
//! only those in sight: there can be thousands. Those whose changes aren't
//! shown come last, as they can outnumber the others.

use gpui_kit::component::{
    h_flex,
    list::{ListDelegate, ListItem, ListState},
    tooltip::Tooltip,
    ActiveTheme as _, IndexPath,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, rems, App, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, WeakEntity, Window,
};

use super::Changes;
use crate::{
    design::space,
    right_panel::diff::{line_counts, Group},
};
use rho_ui_core::LeftOutFile;

/// A file a pull request changes.
#[derive(Clone, Debug, PartialEq, Eq)]
struct File {
    /// Its path in the repository, the new one if it was renamed.
    path: SharedString,
    added: usize,
    deleted: usize,
}

/// Files under one heading, their folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Section {
    title: SharedString,
    files: Vec<File>,
    /// Whether the diff has them.
    is_shown: bool,
}

/// The folder and the name of the file at `path`.
fn split(path: &str) -> (&str, &str) {
    path.rsplit_once('/').unwrap_or(("", path))
}

/// Puts `group`'s files in the list's order, the diff's too: by folder, so
/// that each is there once.
pub(super) fn sort(group: &mut Group) {
    group
        .files
        .sort_by(|a, b| split(a.path()).cmp(&split(b.path())));
}

/// The list of `group`'s files, sorted, and those `left_out` of it. The
/// files at the top of the repository go under its name, `repository`.
pub(super) fn sections(repository: &str, group: &Group, left_out: &[LeftOutFile]) -> Vec<Section> {
    let count = |count: u64| usize::try_from(count).unwrap_or(usize::MAX);
    let mut sections: Vec<Section> = Vec::new();
    let mut last = None;
    for file in &group.files {
        let (folder, _) = split(file.path());
        if last != Some(folder) {
            last = Some(folder);
            sections.push(Section {
                title: if folder.is_empty() {
                    repository
                } else {
                    folder
                }
                .to_owned()
                .into(),
                files: Vec::new(),
                is_shown: true,
            });
        }
        let Some(section) = sections.last_mut() else {
            continue;
        };
        // A file that turns into a link is one, though git writes it as two.
        match section.files.last_mut() {
            Some(same) if same.path == *file.path() => {
                same.added += file.additions();
                same.deleted += file.deletions();
            }
            _ => section.files.push(File {
                path: file.path().clone(),
                added: file.additions(),
                deleted: file.deletions(),
            }),
        }
    }
    if !left_out.is_empty() {
        let files = left_out.iter().map(|file| File {
            path: file.path.clone().into(),
            added: count(file.additions),
            deleted: count(file.deletions),
        });
        sections.push(Section {
            title: "Not shown".into(),
            files: files.collect(),
            is_shown: false,
        });
    }
    sections
}

/// How many files `sections` has, and the lines they add and remove.
pub(super) fn totals(sections: &[Section]) -> (u64, usize, usize) {
    let files = sections.iter().flat_map(|section| &section.files);
    files.fold((0, 0, 0), |(count, added, deleted), file| {
        (count + 1, added + file.added, deleted + file.deleted)
    })
}

/// The files, for Kit's list.
pub(super) struct FileList {
    changes: WeakEntity<Changes>,
    sections: Vec<Section>,
    selected: Option<IndexPath>,
}

impl FileList {
    pub(super) fn new(changes: WeakEntity<Changes>) -> Self {
        Self {
            changes,
            sections: Vec::new(),
            selected: None,
        }
    }

    pub(super) fn set_sections(&mut self, sections: Vec<Section>) {
        self.sections = sections;
    }

    /// Where the file at `path` is, if the diff has it.
    pub(super) fn row_of(&self, path: &str) -> Option<IndexPath> {
        let sections = self.sections.iter().enumerate();
        sections
            .filter(|(_, section)| section.is_shown)
            .find_map(|(at, section)| {
                let row = section.files.iter().position(|file| file.path == path)?;
                Some(IndexPath::new(row).section(at))
            })
    }

    /// The paths listed, those the diff doesn't have last, for UI tests.
    #[cfg(test)]
    pub(super) fn paths(&self) -> Vec<(String, bool)> {
        let of = |section: &'_ Section| {
            let is_shown = section.is_shown;
            let paths = section.files.iter().map(|file| file.path.to_string());
            paths.map(|path| (path, is_shown)).collect::<Vec<_>>()
        };
        self.sections.iter().flat_map(of).collect()
    }
}

impl ListDelegate for FileList {
    type Item = ListItem;

    fn sections_count(&self, _: &App) -> usize {
        self.sections.len()
    }

    fn items_count(&self, section: usize, _: &App) -> usize {
        self.sections
            .get(section)
            .map_or(0, |section| section.files.len())
    }

    fn is_item_disabled(&self, ix: IndexPath, _: &App) -> bool {
        self.sections
            .get(ix.section)
            .is_none_or(|section| !section.is_shown)
    }

    fn render_section_header(
        &mut self,
        section: usize,
        _: &mut Window,
        cx: &mut Context<'_, ListState<Self>>,
    ) -> Option<impl IntoElement> {
        let title = self.sections.get(section)?.title.clone();
        Some(
            h_flex()
                .w_full()
                .h(rems(2.25))
                .items_end()
                .px_2()
                .pb_1()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        // Long folders differ at their end.
                        .text_ellipsis_start()
                        .child(title),
                ),
        )
    }

    fn render_item(
        &mut self,
        ix: IndexPath,
        _: &mut Window,
        cx: &mut Context<'_, ListState<Self>>,
    ) -> Option<ListItem> {
        let section = self.sections.get(ix.section)?;
        let file = section.files.get(ix.row)?;
        let (_, name) = split(&file.path);
        let path = file.path.clone();
        let mut label = format!("{path}, {} added, {} deleted", file.added, file.deleted);
        if !section.is_shown {
            label.push_str(", not shown");
        }
        Some(
            ListItem::new(SharedString::from(format!("pull-request-file-{path}")))
                .h_7()
                .py_0()
                .px_2()
                .text_sm()
                .rounded(cx.theme().radius)
                .disabled(!section.is_shown)
                .accessibility_label(label)
                .child(
                    h_flex()
                        .min_w_0()
                        .gap(space::SIBLING)
                        .child(
                            div()
                                .id("name")
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_ellipsis_start()
                                // Its folder is over it, but not over one
                                // that isn't shown.
                                .when(!section.is_shown, |this| {
                                    this.tooltip(move |window, cx| {
                                        Tooltip::new(path.clone()).build(window, cx)
                                    })
                                })
                                .child(name.to_owned()),
                        )
                        .child(line_counts(file.added, file.deleted, cx)),
                ),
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
        let section = |ix: IndexPath| self.sections.get(ix.section);
        let file = (self.selected).and_then(|ix| section(ix)?.files.get(ix.row));
        let Some(path) = file.map(|file| file.path.clone()) else {
            return;
        };
        let changes = self.changes.clone();
        window.defer(cx, move |window, cx| {
            let _ = changes.update(cx, |changes, cx| changes.pick(path, window, cx));
        });
    }

    fn cancel(&mut self, window: &mut Window, cx: &mut Context<'_, ListState<Self>>) {
        let changes = self.changes.clone();
        // Else it would go on to shut the panel, over a narrow page.
        let is_listing = changes.read_with(cx, |changes, _| changes.is_listing());
        if is_listing.unwrap_or(false) {
            cx.stop_propagation();
        }
        window.defer(cx, move |window, cx| {
            let _ = changes.update(cx, |changes, cx| changes.close_files(window, cx));
        });
    }
}
