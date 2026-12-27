//! Settings in a narrow window ([`Room::Page`]), a phone's: the list of
//! pages fills the dialog, then the page picked from it, with a way back.
//! Kit draws the two side by side, so the one not shown gets no width and
//! isn't painted, which also keeps the keyboard out of it.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::ObservedElement;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    setting::{SettingGroup, SettingItem, SettingPage, Settings as SettingsPanel},
    ActiveTheme as _,
};
use gpui_kit::{
    div, rems, App, Context, Div, FocusHandle, Focusable as _, FontWeight, InteractiveElement as _,
    ParentElement as _, Pixels, Rems, SharedString, Stateful, StyleRefinement, Styled, Window,
};

use super::{dialog_size, page_header, SettingsView, CLOSE_ROOM_REMS, PAGES_REMS};
use crate::window_fit::Room;

/// Room on the left of a page's title for the button back to the list.
const BACK_ROOM_REMS: f32 = 3.;
/// A page's padding at each side, Kit's.
const PAGE_REMS: f32 = 1.;
/// A group's padding at each side, Kit's.
const GROUP_REMS: f32 = 1.;
/// Room beside the search box for the dialog's close button.
const SEARCH_CLOSE_REMS: f32 = 2.;

/// What the dialog shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Front {
    /// The list of pages, and the page beside it.
    Both,
    /// The list alone.
    List,
    /// The page alone.
    Page,
}

impl Front {
    /// A group of `items`, painted unless its page isn't shown. The list's
    /// search needs it either way, and finds every item by `name`, its
    /// page's title: Kit's looks at no title of a page.
    pub(super) fn group(
        self,
        name: &'static str,
        items: impl IntoIterator<Item = SettingItem>,
    ) -> SettingGroup {
        let group = match self {
            Self::Both | Self::Page => SettingGroup::new(),
            Self::List => SettingGroup::new().invisible(),
        };
        group.items(items.into_iter().map(|mut item| {
            let (SettingItem::Item { keywords, .. } | SettingItem::Element { keywords, .. }) =
                &mut item;
            keywords.push(name.into());
            item
        }))
    }

    /// `page` with its title as this shows it.
    pub(super) fn page(self, page: SettingPage) -> SettingPage {
        match self {
            Self::Both => page,
            Self::List => page.header_style(&StyleRefinement::default().invisible()),
            Self::Page => page.header_style(&page_header().pl(rems(BACK_ROOM_REMS))),
        }
    }

    /// Kit's panel with the list as wide as this shows it, drawn in `pages`.
    pub(super) fn panel(
        self,
        pages: StyleRefinement,
        search: StyleRefinement,
        window: &Window,
        cx: &App,
    ) -> SettingsPanel {
        // Kit keeps the list's width by ID.
        let (id, width, pages, search) = match self {
            Self::Both => {
                let pages = pages.rounded_l(cx.theme().radius_lg);
                return SettingsPanel::new("settings")
                    .sidebar_width(window.rem_size() * PAGES_REMS)
                    .sidebar_style(&pages)
                    .header_style(&search);
            }
            Self::List => (
                "settings-list",
                dialog_size(window, cx).width,
                pages.rounded(cx.theme().radius_lg),
                search.pr(rems(SEARCH_CLOSE_REMS)),
            ),
            Self::Page => ("settings-page", Pixels::ZERO, pages.invisible(), search),
        };
        SettingsPanel::new(id)
            .sidebar_width(width)
            .sidebar_size_range(width..width)
            .sidebar_style(&pages)
            .header_style(&search)
    }
}

/// Which of the two a narrow window shows.
pub(super) struct Narrow {
    listed: bool,
    /// Kit's panel says only that it changed: it is a page picked when a
    /// press or Enter came just before, and the search is as it was.
    pressed: bool,
    query: SharedString,
    /// Has the keyboard when no field was picked, so a phone's own keyboard
    /// stays down.
    focus: FocusHandle,
}

impl Narrow {
    pub(super) fn new(window: &Window, cx: &App) -> Self {
        Self {
            listed: Room::of(window) == Room::Page,
            pressed: false,
            query: SharedString::default(),
            focus: cx.focus_handle(),
        }
    }
}

impl SettingsView {
    pub(super) fn front(&self, window: &Window) -> Front {
        match Room::of(window) {
            Room::Sides => Front::Both,
            Room::Page if self.narrow.listed => Front::List,
            Room::Page => Front::Page,
        }
    }

    /// Puts the keyboard where a page leaves it: in the search box, or in no
    /// field in a narrow window.
    pub(super) fn focus_view(&self, window: &mut Window, cx: &mut App) {
        let handle = match self.front(window) {
            Front::Both => self.panel.focus_handle(cx),
            Front::List | Front::Page => self.narrow.focus.clone(),
        };
        window.focus(&handle, cx);
    }

    /// Keeps the keyboard in the dialog, in no field, as the control that had
    /// it goes.
    pub(super) fn focus_no_field(&self, window: &mut Window, cx: &mut App) {
        window.focus(&self.narrow.focus, cx);
    }

    /// Puts the keyboard in the search box, on the list in a narrow window.
    pub(super) fn find(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.narrow.listed = true;
        window.focus(&self.panel.focus_handle(cx), cx);
        cx.notify();
    }

    /// Shows the page chosen, not the list, in a narrow window.
    pub(super) fn show_page(&mut self) {
        self.narrow.listed = false;
    }

    /// Notes a press or Enter until the next frame: what it picks has
    /// changed the panel by then, and what changes it later isn't a pick.
    fn pressed(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.narrow.pressed = true;
        cx.on_next_frame(window, |this, _, _| this.narrow.pressed = false);
    }

    /// Shows the page picked from the list, once Kit's panel has changed.
    pub(super) fn panel_changed(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.leave_compare(cx);
        let pressed = std::mem::take(&mut self.narrow.pressed);
        let query = self.panel.read(cx).query(cx);
        if query != self.narrow.query {
            self.narrow.query = query;
        } else if pressed {
            // In a wide window too, for when it narrows.
            let listed = self.front(window) == Front::List;
            self.narrow.listed = false;
            if listed {
                self.focus_view(window, cx);
                cx.notify();
            }
        }
    }

    /// `view`, the dialog's, with what a narrow window adds to it.
    pub(super) fn narrowed(
        &self,
        view: ObservedElement<Stateful<Div>>,
        front: Front,
        cx: &mut Context<'_, Self>,
    ) -> ObservedElement<Stateful<Div>> {
        // In a wide window too: it may have the keyboard as the window widens.
        let view = view
            .track_focus(&self.narrow.focus)
            .capture_any_mouse_up(cx.listener(|this, _, window, cx| this.pressed(window, cx)))
            .capture_key_down(
                cx.listener(|this, event: &gpui_kit::KeyDownEvent, window, cx| {
                    if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                        this.pressed(window, cx);
                    }
                }),
            );
        if front == Front::Both {
            return view;
        }
        // The comparison of Sync settings has its own way back.
        let back = (front == Front::Page && !self.is_comparing()).then(|| {
            div().absolute().top_3p5().left_2().child(
                Button::new("settings-back")
                    .ghost()
                    .icon(Lucide::ArrowLeft)
                    .accessibility_label("All settings")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.narrow.listed = true;
                        this.focus_view(window, cx);
                        cx.notify();
                    })),
            )
        });
        view.relative().overflow_hidden().children(back)
    }
}

/// A page's header with room under the title for [`under_title`].
pub(super) fn header_over_tools() -> StyleRefinement {
    page_header().pl(rems(BACK_ROOM_REMS)).pb(rems(2.5))
}

/// The line of a page's title, `name`, with `beside` right after it and
/// `action`, if it has one, at its end. Kit gives what is beside a title no
/// more room than it needs, so this lies over the title.
pub(super) fn title_line(
    name: &'static str,
    beside: Div,
    action: Option<Div>,
    front: Front,
    window: &Window,
    cx: &App,
) -> Div {
    let before = match front {
        Front::Both => PAGES_REMS + PAGE_REMS,
        Front::List | Front::Page => BACK_ROOM_REMS,
    };
    let across = dialog_size(window, cx).width / window.rem_size() - before - CLOSE_ROOM_REMS;
    h_flex()
        .absolute()
        .left_0()
        .w(rems(across))
        .child(div().invisible().child(name))
        .child(beside.flex_1().min_w_0())
        // `beside` takes no room here where it lies under the title.
        .children(action.map(Styled::ml_auto))
}

/// `tools`, a page's machine, project and the like, in a row of their own
/// under its title, which has no room beside it for them.
pub(super) fn under_title(tools: Div, window: &Window, cx: &App) -> Div {
    let across = dialog_size(window, cx).width / window.rem_size() - 2. * PAGE_REMS;
    tools
        .absolute()
        .top(rems(2.25))
        .left(rems(PAGE_REMS - BACK_ROOM_REMS))
        .w(rems(across))
        .font_weight(FontWeight::NORMAL)
}

/// How wide a page's row is in a narrow window, where a control may not fit;
/// `None` in a wide one, whose rows hold every control.
pub(super) fn row_width(window: &Window, cx: &App) -> Option<Pixels> {
    let padding = window.rem_size() * 2. * (PAGE_REMS + GROUP_REMS);
    (Room::of(window) == Room::Page).then(|| dialog_size(window, cx).width - padding)
}

/// How wide a menu opens: `most` rems, or what the window has room for.
pub(super) fn menu_width(most: f32, window: &Window) -> Rems {
    rems(most.min(window.viewport_size().width / window.rem_size() - 2.))
}
