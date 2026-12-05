//! The mark that slides from tab to tab in the panel's header as the
//! selection moves, as Kit's `TabBar` indicator does. Kit's `TabBar` takes
//! no drag and no × of its own, so the panel's tabs are its own, and so is
//! their mark. At rest, the selected tab shows Kit's own selected look and
//! no mark is drawn.

use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::base::{spring, TestSupportExt as _};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{
    div, AnyElement, App, Bounds, ElementId, EntityId, InteractiveElement as _, IntoElement,
    Pixels, Styled as _, Window,
};

use super::tabs::TabKey;

/// Where one session's tabs were drawn while it was last on screen: what
/// its mark slides between. Clones share it.
#[derive(Clone)]
pub(super) struct TabSpots {
    /// Keys the mark's motion: each session's starts where its tab is.
    id: ElementId,
    spots: Rc<RefCell<Spots>>,
}

#[derive(Default)]
struct Spots {
    /// In the order drawn, the first first: the mark is laid out in it.
    tabs: Vec<(TabKey, Bounds<Pixels>)>,
    /// Where the last frame headed the mark, from the first tab.
    placed: Option<(Pixels, Pixels)>,
}

impl TabSpots {
    pub(super) fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            spots: Rc::default(),
        }
    }

    /// `key`'s tab, `index` in the row, was drawn at `bounds`. Drawn
    /// selected (`selected`) elsewhere than the mark was headed, as after a
    /// tab before it closed, `panel` draws again next frame to head it
    /// there: nothing else may draw it.
    pub(super) fn tab_drawn(
        &self,
        tab: (TabKey, usize),
        bounds: Bounds<Pixels>,
        selected: Option<EntityId>,
        window: &mut Window,
    ) {
        let (key, index) = tab;
        let mut spots = self.spots.borrow_mut();
        let tabs = &mut spots.tabs;
        tabs.retain(|(drawn, _)| *drawn != key);
        tabs.insert(index.min(tabs.len()), (key, bounds));
        if let Some(panel) = selected {
            if spots.spot(key) != spots.placed {
                window.on_next_frame(move |_, cx| cx.notify(panel));
            }
        }
    }

    /// Forgets the tabs `gone` says are closed.
    pub(super) fn forget_tabs(&self, gone: impl Fn(TabKey) -> bool) {
        self.spots.borrow_mut().tabs.retain(|(key, _)| !gone(*key));
    }

    /// Forgets every spot, as the session leaves the screen: what changes
    /// while it is away, such as a terminal's title, moves its tabs.
    pub(super) fn forget(&self) {
        *self.spots.borrow_mut() = Spots::default();
    }
}

impl Spots {
    /// Where `key`'s tab was from the first tab, once drawn: its left edge
    /// and its width.
    fn spot(&self, key: TabKey) -> Option<(Pixels, Pixels)> {
        let (_, first) = self.tabs.first()?;
        let (_, tab) = self.tabs.iter().find(|(drawn, _)| *drawn == key)?;
        Some((tab.left() - first.left(), tab.size.width))
    }
}

/// The mark on its way to `selected`'s tab, of the session `spots` holds,
/// on the theme's move spring, to lay out in the first tab, under the
/// others; `None` once it is there, or until the tab was drawn. In the
/// first tab, it takes no place of its own among the row's children, which
/// the row scrolls into view by index.
pub(super) fn mark(
    spots: &TabSpots,
    selected: TabKey,
    window: &mut Window,
    cx: &mut App,
) -> Option<AnyElement> {
    let to = spots.spots.borrow().spot(selected);
    spots.spots.borrow_mut().placed = to;
    let to = to?;
    let policy = cx.theme().motion_tokens().spring_move;
    let left = spring(
        ElementId::from((spots.id.clone(), "left")),
        to.0,
        policy,
        window,
        cx,
    );
    let width = spring(
        ElementId::from((spots.id.clone(), "width")),
        to.1,
        policy,
        window,
        cx,
    );
    // Springs come to rest exactly on their target.
    if (left, width) == to {
        return None;
    }
    // As the selected tab's own look: Kit's ghost button, selected
    // (`secondary_active`, at the theme's radius).
    let mark = div()
        .id("panel-tab-mark")
        .test_support()
        .absolute()
        .top_0()
        .bottom_0()
        .left(left)
        .w(width.max(Pixels::ZERO))
        .rounded(cx.theme().radius)
        .bg(cx.theme().tokens.secondary_active);
    Some(mark.into_any_element())
}
