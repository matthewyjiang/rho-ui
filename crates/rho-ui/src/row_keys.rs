//! Walking a list's rows with the keyboard. The list is one Tab stop: the
//! arrows move a highlight through its rows, Enter or Space opens the
//! highlighted one, and Shift+F10 or the menu key opens its menu. The
//! list's search box can take the same keys but Space, so the user needn't
//! leave it.
//!
//! A view keeps a [`RowCursor`] over its rows' keys and gives it the rows
//! again whenever they change ([`RowCursor::follow`]). As it renders, it
//! calls [`RowCursor::follow_keyboard`] and passes every row through
//! [`RowCursor::mark`]. It hears the keys through [`RowCursor::list`]
//! on the list and [`listen`] on a search box.
//! Kit's `List` does this only for rows it draws itself, all one height.
//! Kit's `Tree` keeps its own selection, which the cursor then takes
//! ([`RowCursor::set`]), and folds by its own actions, sent to the
//! highlighted row ([`RowCursor::act`]).

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{input::Search, menu::ShowContextMenu, ActiveTheme as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, Action, App, Context, FocusHandle, Hsla, InteractiveElement, KeyBinding, ParentElement,
    Role, StatefulInteractiveElement, Styled, Window,
};

use crate::FindInTranscript;

/// A key a list of rows takes, and the action it is bound to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Action)]
#[action(namespace = rho_ui, no_json)]
pub(crate) enum RowKey {
    Previous,
    Next,
    /// Do what a click on the highlighted row does.
    Open,
    /// Open the highlighted row's context menu.
    Menu,
    /// Leave the list.
    Leave,
}

/// Moves a list's highlighted row, where the user orders the rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Action)]
#[action(namespace = rho_ui, no_json)]
pub(crate) enum MoveRow {
    Up,
    Down,
}

/// The key context of a list, and of a search box that walks one.
const CONTEXT: &str = "Rows";

/// The list's own key context beside [`CONTEXT`]: a search box types what
/// is bound here.
const LIST_CONTEXT: &str = "RowList";

/// The key context around a list whose rows hold Tab stops ([`leaves`]).
const AROUND_CONTEXT: &str = "AroundRows";

/// Binds the keys. Kit's single-line input passes these on, so they work
/// from a search box. Call it after `gpui_kit::init`, whose Shift+F10 it
/// overrides.
pub(crate) fn init(cx: &mut App) {
    cx.bind_keys(
        [
            ("up", RowKey::Previous),
            ("down", RowKey::Next),
            ("enter", RowKey::Open),
            ("shift-f10", RowKey::Menu),
            // Windows' Apps key, and Menu on Linux. Macs have none.
            ("menu", RowKey::Menu),
            // The same key in a browser.
            ("contextmenu", RowKey::Menu),
            ("escape", RowKey::Leave),
        ]
        .map(|(key, action)| KeyBinding::new(key, action, Some(CONTEXT))),
    );
    cx.bind_keys([
        KeyBinding::new("space", RowKey::Open, Some(LIST_CONTEXT)),
        KeyBinding::new("alt-up", MoveRow::Up, Some(LIST_CONTEXT)),
        KeyBinding::new("alt-down", MoveRow::Down, Some(LIST_CONTEXT)),
        KeyBinding::new("escape", RowKey::Leave, Some(AROUND_CONTEXT)),
    ]);
}

/// Has `element`, a search box's frame, hand `act` the keys that walk the
/// rows under it.
pub(crate) fn listen<E: InteractiveElement, V: 'static>(
    element: E,
    act: fn(&mut V, RowKey, &mut Window, &mut Context<'_, V>),
    cx: &Context<'_, V>,
) -> E {
    element
        .key_context(CONTEXT)
        .on_action(cx.listener(move |view, key: &RowKey, window, cx| act(view, *key, window, cx)))
}

/// Has Find anywhere in `element` be `find`, which takes the keyboard to the
/// search box there, and not the transcript's. In a text box the shortcut is
/// Kit's own action.
pub(crate) fn finds<E: InteractiveElement, V: 'static>(
    element: E,
    find: fn(&mut V, &mut Window, &mut Context<'_, V>),
    cx: &Context<'_, V>,
) -> E {
    element
        .on_action(
            cx.listener(move |view, _: &FindInTranscript, window, cx| find(view, window, cx)),
        )
        .on_action(cx.listener(move |view, _: &Search, window, cx| find(view, window, cx)))
}

/// Has Escape anywhere in `element`, as on a button in a row, leave the list
/// it is around. Not for one that holds a text box.
pub(crate) fn leaves<E: InteractiveElement>(element: E) -> E {
    element.key_context(AROUND_CONTEXT)
}

/// Which of a list's rows the keyboard is at. It holds the row by its key,
/// so it stays on it as rows come, go and move.
pub(crate) struct RowCursor<K> {
    at: Option<At<K>>,
    /// The list's, which has the keyboard whichever row is highlighted, as
    /// a row scrolled off screen isn't drawn.
    list: FocusHandle,
    /// The highlight's, never focused: an action sent to it reaches the
    /// row around it.
    row: FocusHandle,
    /// Which had the keyboard as the list was last drawn, if either did,
    /// which shows the highlight.
    keyboard: Option<Holder>,
}

/// What has the keyboard, of what walks the rows.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Holder {
    Search,
    List,
}

struct At<K> {
    key: K,
    /// Where the row was in the list last seen, for when it leaves.
    ix: usize,
}

impl<K: Clone + PartialEq> RowCursor<K> {
    /// A cursor in no row yet.
    pub(crate) fn new(cx: &App) -> Self {
        Self {
            at: None,
            // GPUI takes this from the handle, not the element it is on.
            list: cx.focus_handle().tab_stop(true),
            row: cx.focus_handle(),
            keyboard: None,
        }
    }

    pub(crate) fn focus_handle(&self) -> &FocusHandle {
        &self.list
    }

    /// Whether the list or its search had the keyboard as last drawn.
    pub(crate) fn has_keyboard(&self) -> bool {
        self.keyboard.is_some()
    }

    pub(crate) fn at(&self) -> Option<&K> {
        self.at.as_ref().map(|at| &at.key)
    }

    /// Where in the rows it is.
    pub(crate) fn index(&self) -> Option<usize> {
        self.at.as_ref().map(|at| at.ix)
    }

    pub(crate) fn clear(&mut self) {
        self.at = None;
    }

    /// Goes to row `ix` of `rows`, or the last if there are fewer.
    pub(crate) fn go_to(&mut self, ix: usize, rows: &[K]) {
        let ix = ix.min(rows.len().saturating_sub(1));
        self.set(rows.get(ix).map(|key| (ix, key.clone())));
    }

    /// Goes to a row, given as its place and key, or to none, as something
    /// else that keeps the rows says.
    pub(crate) fn set(&mut self, at: Option<(usize, K)>) {
        self.at = at.map(|(ix, key)| At { key, ix });
    }

    /// Goes to the next of `rows`, or from none, the first.
    pub(crate) fn next(&mut self, rows: &[K]) {
        self.go_to(self.index().map_or(0, |ix| ix + 1), rows);
    }

    /// Goes to the previous of `rows`, or from none, the last.
    pub(crate) fn previous(&mut self, rows: &[K]) {
        self.go_to(
            self.index().map_or(usize::MAX, |ix| ix.saturating_sub(1)),
            rows,
        );
    }

    /// The list is `rows` now: stays on its row wherever that moved, or if
    /// it left, goes to the one in its place.
    pub(crate) fn follow(&mut self, rows: &[K]) {
        let Some(at) = &self.at else {
            return;
        };
        let ix = rows.iter().position(|key| *key == at.key).unwrap_or(at.ix);
        self.go_to(ix, rows);
    }

    /// Notes, as the list is drawn, whether it or its `search` box has the
    /// keyboard. True when a key just gave it to either, or the list has it
    /// with no row highlighted: the view then scrolls to the highlighted
    /// row, so Enter opens nothing unseen, and in the list goes to one if
    /// none is. Not after a press, which must find its row where it was.
    pub(crate) fn follow_keyboard(
        &mut self,
        search: Option<&FocusHandle>,
        window: &Window,
    ) -> bool {
        let keyboard = if self.list.is_focused(window) {
            Some(Holder::List)
        } else if search.is_some_and(|search| search.is_focused(window)) {
            Some(Holder::Search)
        } else {
            None
        };
        let moved = keyboard.is_some() && keyboard != self.keyboard;
        self.keyboard = keyboard;
        let nowhere = keyboard == Some(Holder::List) && self.at.is_none();
        window.last_input_was_keyboard() && (moved || nowhere)
    }

    /// Makes `element`, which has an accessible name, the list: a Tab stop
    /// that hands `act` the keys. A click in it leaves the keyboard where it
    /// was, as on Kit's Button: a text box in a row must end itself on a
    /// press outside it. The rows' own buttons should be no Tab stops, but
    /// for the highlighted row's in a list that [`leaves`] is around.
    pub(crate) fn list<E: StatefulInteractiveElement, V: 'static>(
        &self,
        element: E,
        act: fn(&mut V, RowKey, &mut Window, &mut Context<'_, V>),
        window: &Window,
        cx: &Context<'_, V>,
    ) -> E {
        let list = element
            .role(Role::ListBox)
            .track_focus(&self.list)
            .on_any_mouse_down(|_, window, _| window.prevent_default());
        // Not for a text box in a row, which has Enter and Escape of its own.
        if self.list.is_focused(window) {
            // The later context replaces the one `listen` sets.
            listen(list, act, cx).key_context(format!("{CONTEXT} {LIST_CONTEXT}").as_str())
        } else {
            list
        }
    }

    /// Makes `row`, which has an ID and an accessible name, the row `key`,
    /// highlighted if the keyboard is at it: with an outline, as a
    /// background says which row is open or hovered.
    pub(crate) fn mark<E>(&self, row: E, key: &K, cx: &App) -> E
    where
        E: StatefulInteractiveElement + ParentElement + Styled,
    {
        self.outline(row, key, Some(cx.theme().ring), cx)
    }

    /// As [`Self::mark`], for a row whose background says already that it is
    /// the one Enter opens: the outline only says that the list itself has
    /// the keyboard, not its search box.
    pub(crate) fn mark_chosen<E>(&self, row: E, key: &K, cx: &App) -> E
    where
        E: StatefulInteractiveElement + ParentElement + Styled,
    {
        let in_list = self.keyboard == Some(Holder::List);
        self.outline(row, key, in_list.then_some(cx.theme().ring), cx)
    }

    fn outline<E>(&self, row: E, key: &K, outline: Option<Hsla>, cx: &App) -> E
    where
        E: StatefulInteractiveElement + ParentElement + Styled,
    {
        let row = row.relative().role(Role::ListBoxOption);
        if self.keyboard.is_none() || self.at() != Some(key) {
            return row;
        }
        let highlight = div()
            .id("row-highlight")
            .test_support()
            .absolute()
            .inset_0()
            .rounded(cx.theme().radius_lg)
            .when_some(outline, |highlight, color| {
                highlight.border_1().border_color(color)
            })
            // Without a size, so no click focuses it.
            .child(div().absolute().size_0().track_focus(&self.row));
        row.aria_active_descendant().child(highlight)
    }

    /// Opens the context menu of the highlighted row, if it has one. Scrolled
    /// away, the row isn't drawn to open it: the view scrolls to it first,
    /// and the menu opens once a frame has drawn it.
    pub(crate) fn open_menu(&self, window: &mut Window, cx: &mut App) {
        if window.is_action_available_in(&ShowContextMenu, &self.row, cx) {
            self.act(&ShowContextMenu, window, cx);
            return;
        }
        let row = self.row.clone();
        // The first callback runs before that frame draws, the second after.
        window.on_next_frame(move |window, _| {
            window.on_next_frame(move |window, cx| {
                row.dispatch_action(&ShowContextMenu, window, cx);
            });
        });
    }

    /// Sends `action` to the highlighted row, and on to what is around it,
    /// if the row is drawn.
    pub(crate) fn act(&self, action: &dyn Action, window: &mut Window, cx: &mut App) {
        self.row.dispatch_action(action, window, cx);
    }
}
