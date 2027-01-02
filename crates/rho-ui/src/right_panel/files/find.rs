//! Finding a file by typing part of its path. What is found takes the
//! tree's place, one file a row, until the field is cleared. The first row
//! is ready for Enter, and the arrows walk them from the field too.
//!
//! [`Index`] has the files in the order they show, made off the UI thread
//! with the tree, so a letter typed only filters and ranks them: that goes
//! at once, and Enter never opens what an earlier query found.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    h_flex,
    input::{InputEvent, InputState},
    list::ListItem,
    scroll::ScrollableElement as _,
    v_flex, ActiveTheme as _, Icon, Sizable as _,
};
use gpui_kit::{
    div, uniform_list, AnyElement, App, AppContext as _, Context, Entity, FocusHandle,
    Focusable as _, InteractiveElement as _, IntoElement, ParentElement as _, ScrollStrategy,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription,
    UniformListScrollHandle, Window,
};

use super::{edit, FilesSurface};
use crate::{
    design::{space, Touch as _},
    held_menu::HeldMenuExt as _,
    link_menu::FileMenu,
    right_panel::{
        changed_files::row_height,
        file_label::{file_label, parts},
        message, RefreshAt,
    },
    row_keys::{self, RowCursor, RowKey},
    sidebar,
    transcript::find::Matcher,
};

/// Files by name and then by path, ignoring case.
#[derive(Default)]
pub(super) struct Index(Vec<SharedString>);

impl Index {
    pub(super) fn of(paths: &[String]) -> Self {
        let mut files: Vec<_> = paths.iter().map(SharedString::from).collect();
        files.sort_by_cached_key(|path| (parts(path).1.to_lowercase(), path.clone()));
        Self(files)
    }
}

/// How well a path matches, best first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Rank {
    /// The name starts with it.
    Name,
    /// A word of the name does.
    NameWord,
    /// A word of the folder does.
    FolderWord,
    /// It is inside a word.
    Within,
}

fn rank(matcher: &Matcher, path: &str) -> Option<Rank> {
    let name = path.len() - parts(path).1.len();
    let ranks = matcher.find(path).map(|found| {
        let at = found.start;
        let before = path[..at].chars().next_back();
        let first = path[at..].chars().next();
        let starts_word = before.is_none_or(|before| {
            !before.is_alphanumeric()
                || (before.is_lowercase() && first.is_some_and(char::is_uppercase))
        });
        match starts_word {
            true if at == name => Rank::Name,
            true if at > name => Rank::NameWord,
            true => Rank::FolderWord,
            false => Rank::Within,
        }
    });
    ranks.min()
}

/// The files of `indexes` that `matcher` finds, the best first.
fn found(matcher: &Matcher, indexes: [&Index; 2]) -> Vec<SharedString> {
    let files = indexes.into_iter().flat_map(|index| &index.0);
    let mut found: Vec<_> = files
        .filter_map(|path| Some((rank(matcher, path)?, path)))
        .collect();
    found.sort_by_key(|(rank, _)| *rank);
    found.into_iter().map(|(_, path)| path.clone()).collect()
}

/// The field, and what it found.
pub(super) struct Find {
    /// Made at the first render, as making one takes a window.
    field: Option<(Entity<InputState>, Subscription)>,
    /// `None` while the field is empty, and the tree shows.
    matcher: Option<Matcher>,
    files: Vec<SharedString>,
    cursor: RowCursor<SharedString>,
    scroll: UniformListScrollHandle,
}

impl Find {
    pub(super) fn new(cx: &App) -> Self {
        Self {
            field: None,
            matcher: None,
            files: Vec::new(),
            cursor: RowCursor::new(cx),
            scroll: UniformListScrollHandle::new(),
        }
    }

    /// Whether what it found shows in the tree's place.
    pub(super) fn is_on(&self) -> bool {
        self.matcher.is_some()
    }

    /// Scrolls to the highlighted row.
    fn reveal(&self) {
        if let Some(ix) = self.cursor.index() {
            self.scroll.scroll_to_item(ix, ScrollStrategy::Nearest);
        }
    }
}

impl FilesSurface {
    fn find_field(
        &mut self,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Entity<InputState> {
        let (field, _) = self.find.field.get_or_insert_with(|| {
            let field = cx.new(|cx| InputState::new(window, cx).placeholder("Find a file"));
            let typed = cx.subscribe(&field, |this, field, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    this.find.matcher = Matcher::new(field.read(cx).value().trim());
                    this.find_again();
                    this.find.cursor.go_to(0, &this.find.files);
                    this.find.scroll.scroll_to_item(0, ScrollStrategy::Top);
                    cx.notify();
                }
            });
            (field, typed)
        });
        field.clone()
    }

    /// Takes the keyboard to the field, if there are files to find.
    pub(super) fn focus_find(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.has_files() {
            let field = self.find_field(window, cx);
            field.update(cx, |field, cx| field.focus(window, cx));
        } else {
            cx.propagate();
        }
    }

    /// Finds the same in the files there are now.
    pub(super) fn find_again(&mut self) {
        self.find.files =
            self.find.matcher.as_ref().map_or_default(|matcher| {
                found(matcher, [&self.index, &Index::of(&self.unlisted)])
            });
        self.find.cursor.follow(&self.find.files);
    }

    /// The list that shows: what was found, or the tree.
    pub(super) fn list_focus(&self) -> &FocusHandle {
        if self.find.is_on() {
            self.find.cursor.focus_handle()
        } else {
            self.cursor.focus_handle()
        }
    }

    /// Keeps the row that Enter opens in sight.
    pub(super) fn follow_find(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let field = self.find_field(window, cx).focus_handle(cx);
        if self.find.cursor.follow_keyboard(Some(&field), window) {
            if self.find.cursor.at().is_none() {
                self.find.cursor.go_to(0, &self.find.files);
            }
            self.find.reveal();
        }
    }

    /// Does what `key`, pressed in the field or the rows, asks.
    fn find_key(&mut self, key: RowKey, window: &mut Window, cx: &mut Context<'_, Self>) {
        let find = &mut self.find;
        match key {
            // The panel knows where to.
            RowKey::Leave if !find.is_on() => return cx.propagate(),
            RowKey::Leave => {
                let field = self.find_field(window, cx);
                field.update(cx, |field, cx| {
                    field.clean(window, cx);
                    field.focus(window, cx);
                });
            }
            RowKey::Previous => find.cursor.previous(&find.files),
            RowKey::Next => find.cursor.next(&find.files),
            RowKey::Open => {
                if let Some(path) = find.cursor.at().cloned() {
                    self.open_found(path, cx);
                }
            }
            RowKey::Menu => {
                find.reveal();
                find.cursor.open_menu(window, cx);
            }
        }
        self.find.reveal();
        cx.notify();
    }

    /// Shows the file at `path` under what was found, and selects it in the
    /// tree for when that is back.
    fn open_found(&mut self, path: SharedString, cx: &mut Context<'_, Self>) {
        self.select(&path, cx);
        self.open_file(path, cx);
    }

    /// The field and Refresh, and under them whether files are missing.
    pub(super) fn render_controls(
        &mut self,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> impl IntoElement {
        let field = self.find_field(window, cx);
        let field = sidebar::search_field(&field, cx)
            .touch_row(window)
            .aria_label("Find a file");
        let field = div()
            .id("files-find")
            .test_support()
            .flex_1()
            .min_w_0()
            .child(field);
        let field = row_keys::listen(field, Self::find_key, cx);
        let refresh = self.refresh_button(RefreshAt::Toolbar, cx);
        let cut = self.listing.truncated.then(|| {
            div()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(format!(
                    "First {} files (truncated)",
                    self.listing.paths.len()
                ))
        });
        v_flex()
            .flex_shrink_0()
            .gap(space::SIBLING)
            .pl_3()
            .pr_2()
            .py_2()
            .child(
                h_flex()
                    .gap(space::PART)
                    .child(field)
                    .child(refresh.touch_area(window)),
            )
            .children(cut)
    }

    /// The files found, each a row that opens it, with its menu.
    pub(super) fn render_found(&self, window: &Window, cx: &mut Context<'_, Self>) -> AnyElement {
        let space = div().flex_1().min_h_0();
        if self.find.files.is_empty() {
            return space
                .child(message("No matching files", None))
                .into_any_element();
        }
        let rows = cx.processor(|this, range: std::ops::Range<usize>, window, cx| {
            let unsaved = this.unsaved_here(cx);
            range
                .filter_map(|ix| this.find.files.get(ix))
                .map(|path| {
                    let is_unsaved = unsaved.iter().any(|file| file == path);
                    let mark = is_unsaved.then(|| edit::dot("files-row-unsaved", cx));
                    this.render_hit(path, mark, window, cx)
                })
                .collect::<Vec<_>>()
        });
        // Raw GPUI: Kit's `List` makes an entry for every row, and looks a row
        // up by going through them, for up to every file of the folder.
        let rows = uniform_list("files-found-rows", self.find.files.len(), rows)
            .track_scroll(&self.find.scroll)
            .size_full()
            .px_3();
        let list = div()
            .id("files-found")
            .test_support()
            .aria_label("Files found")
            .relative()
            .size_full()
            .child(rows)
            .vertical_scrollbar(&self.find.scroll);
        let list = self.find.cursor.list(list, Self::find_key, window, cx);
        space.child(list).into_any_element()
    }

    fn render_hit(
        &self,
        path: &SharedString,
        mark: Option<impl IntoElement>,
        window: &Window,
        cx: &Context<'_, Self>,
    ) -> AnyElement {
        let theme = cx.theme();
        let open = {
            let path = path.clone();
            cx.listener(move |this, _, _, cx| {
                let ix = this.find.files.iter().position(|file| *file == path);
                this.find.cursor.set(ix.map(|ix| (ix, path.clone())));
                this.open_found(path.clone(), cx);
                this.find.reveal();
            })
        };
        let icon = Icon::new(Lucide::File)
            .small()
            .text_color(theme.muted_foreground);
        let row = ListItem::new(SharedString::from(format!("files-found-{path}")))
            .accessibility_label(path.clone())
            .selected(self.find.cursor.at() == Some(path))
            .w_full()
            .p_0()
            .text_sm()
            .rounded(theme.radius)
            .on_click(open)
            .child(
                // Padded here, as in the tree, for the outline around the row.
                h_flex()
                    .h(row_height(window))
                    .px_2()
                    .min_w_0()
                    .gap(space::SIBLING)
                    .child(icon)
                    .child(file_label(
                        path,
                        self.find.matcher.as_ref(),
                        |name| name,
                        cx,
                    ))
                    .children(mark),
            );
        let row = self.find.cursor.mark_chosen(row, path, cx);
        let (links, folder, path) = (self.links.clone(), self.place.path.clone(), path.clone());
        row.held_menu(&self.menu, move |menu, _, cx| {
            links.file_menu(FileMenu::Tree, &folder, &path, menu, cx)
        })
        .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_comes_before_a_folder_and_a_word_before_its_inside() {
        let paths = [
            "app/discarded.rs",
            "app/input_card/control.rs",
            "ui/lead_card.rs",
            "ui/MessageCard.swift",
            "sidebar/cards.rs",
            "sidebar/Card.rs",
            "app/main.rs",
        ];
        let index = Index::of(&paths.map(str::to_owned));
        let matcher = Matcher::new("card").unwrap();
        assert_eq!(
            found(&matcher, [&index, &Index::default()]),
            [
                "sidebar/Card.rs",
                "sidebar/cards.rs",
                "ui/lead_card.rs",
                "ui/MessageCard.swift",
                "app/input_card/control.rs",
                "app/discarded.rs",
            ]
        );
    }
}
