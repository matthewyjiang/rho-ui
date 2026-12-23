//! The tree from the keyboard. Kit's tree keeps the rows, which of them is
//! selected, and folds its folders; the cursor follows its selection, so
//! the arrows go on from a row the user clicked or a link showed.

use gpui_kit::base::{
    actions::{Confirm, SelectLeft, SelectRight},
    TestSupportExt as _,
};
use gpui_kit::{
    Action, App, Context, Div, InteractiveElement as _, IntoElement, KeyBinding,
    ParentElement as _, ScrollStrategy, Stateful, StatefulInteractiveElement as _, Styled as _,
    Window,
};

use super::FilesSurface;
use crate::row_keys::RowKey;

/// The key context around the tree, for what only a tree does.
const CONTEXT: &str = "FilesTree";

/// Binds the keys that open and shut a folder, as in Kit's tree, which
/// hears its own only while it has the keyboard itself.
pub(crate) fn init(cx: &mut App) {
    super::edit::init(cx);
    cx.bind_keys([
        KeyBinding::new("left", SelectLeft, Some(CONTEXT)),
        KeyBinding::new("right", SelectRight, Some(CONTEXT)),
    ]);
}

impl FilesSurface {
    /// Puts the cursor on the row the tree selects.
    pub(super) fn follow_selection(&mut self, cx: &App) {
        let tree = self.tree.read(cx);
        let ix = tree.selected_index();
        let at = ix.and_then(|ix| Some((ix, tree.entry(ix)?.item().id.clone())));
        self.cursor.set(at);
    }

    /// Selects row `ix`, if the tree has it, and scrolls to it.
    fn go_to(&mut self, ix: usize, cx: &mut Context<'_, Self>) {
        self.tree.update(cx, |tree, cx| {
            if tree.entry(ix).is_some() {
                tree.set_selected_index(Some(ix), cx);
                tree.scroll_to_item(ix, ScrollStrategy::Nearest);
            }
        });
        self.follow_selection(cx);
    }

    /// Shows the highlight while the tree has the keyboard, and as it gets
    /// it, scrolls to it. With none, it goes to the open file's row, else
    /// the first.
    pub(super) fn follow_keyboard(&mut self, window: &Window, cx: &mut Context<'_, Self>) {
        if !self.cursor.follow_keyboard(None, window) {
            return;
        }
        let open = self.open.as_ref();
        let ix = self.cursor.index().or_else(|| {
            let tree = self.tree.read(cx);
            open.and_then(|open| tree.index_of(&open.path))
        });
        self.go_to(ix.unwrap_or(0), cx);
    }

    /// `tree`, the element around Kit's, as a list that takes the keys.
    pub(super) fn keyed(
        &self,
        tree: Stateful<Div>,
        window: &Window,
        cx: &Context<'_, Self>,
    ) -> impl IntoElement {
        let list = self.cursor.focus_handle().clone();
        let tree = tree
            // Before the list takes the focus, for tests to see that.
            .test_support()
            .aria_label("Files")
            // A click takes the keyboard to the tree, for the arrows to go
            // on from there: to the list, after Kit's tree inside takes it.
            // Its scrollbar keeps a press to itself.
            .on_any_mouse_down(move |_, window, cx| window.focus(&list, cx));
        let tree = self.cursor.list(tree, Self::row_key, window, cx);
        gpui_kit::div()
            .key_context(CONTEXT)
            .on_action(cx.listener(|this, fold: &SelectLeft, window, cx| {
                this.have_tree(fold, window, cx);
            }))
            .on_action(cx.listener(|this, unfold: &SelectRight, window, cx| {
                this.have_tree(unfold, window, cx);
            }))
            .flex_1()
            .min_h_0()
            .child(tree)
    }

    /// Does what `key`, pressed in the tree, asks.
    fn row_key(&mut self, key: RowKey, window: &mut Window, cx: &mut Context<'_, Self>) {
        let at = self.cursor.index();
        match key {
            RowKey::Previous => self.go_to(at.map_or(0, |ix| ix.saturating_sub(1)), cx),
            RowKey::Next => self.go_to(at.map_or(0, |ix| ix + 1), cx),
            RowKey::Open => self.open_highlighted(window, cx),
            RowKey::Menu => {
                self.reveal_highlight(cx);
                self.cursor.open_menu(window, cx);
            }
            // The panel knows where to.
            RowKey::Leave => cx.propagate(),
        }
    }

    /// Has Kit's tree do `action` to the highlighted row. Scrolled away with
    /// the mouse, the row isn't drawn to hear it: this press brings it back,
    /// the next acts.
    fn have_tree(&self, action: &dyn Action, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.reveal_highlight(cx);
        self.cursor.act(action, window, cx);
    }

    /// Scrolls the highlighted row into view.
    fn reveal_highlight(&self, cx: &mut Context<'_, Self>) {
        if let Some(ix) = self.cursor.index() {
            self.tree.update(cx, |tree, cx| {
                tree.scroll_to_item(ix, ScrollStrategy::Nearest);
                cx.notify();
            });
        }
    }

    /// Opens the highlighted file, or has the tree open or shut the folder.
    fn open_highlighted(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(entry) = self.tree.read(cx).selected_entry() else {
            return;
        };
        if entry.is_folder() {
            self.have_tree(&Confirm { secondary: false }, window, cx);
        } else {
            let path = entry.item().id.clone();
            // The file takes room from the tree, which keeps the row in it.
            if let Some(ix) = self.cursor.index() {
                self.go_to(ix, cx);
            }
            self.open_file(path, cx);
        }
    }
}
