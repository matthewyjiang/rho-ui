//! Settings in a narrow window ([`Room::Page`]), a phone's: the list of
//! pages fills the dialog, then the page picked from it, with a way back.
//! Kit draws the two side by side, so the one not shown gets no width and
//! isn't painted, which also keeps the keyboard out of it.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::ObservedElement;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    setting::{SettingGroup, SettingItem, SettingPage},
    ActiveTheme as _, WindowExt as _,
};
use gpui_kit::{
    div, rems, App, Context, Div, FocusHandle, Focusable as _, FontWeight, InteractiveElement as _,
    ParentElement as _, Pixels, Role, SharedString, Stateful, StatefulInteractiveElement as _,
    StyleRefinement, Styled, Window,
};

use super::{dialog_size, page_header, space, SettingsView, CLOSE_ROOM_REMS, PAGES_REMS};
use crate::{title_bar::whole_on_hover, window_fit::Room};

/// Room on the left of a page's title for the button back to the list.
pub(super) const BACK_ROOM_REMS: f32 = 3.;
/// A page's padding at each side, Kit's.
const PAGE_REMS: f32 = 1.;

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
}

/// Which of the two a narrow window shows.
pub(super) struct Narrow {
    listed: bool,
    /// Has the keyboard when no field was picked, so a phone's own keyboard
    /// stays down.
    focus: FocusHandle,
}

impl Narrow {
    pub(super) fn new(window: &Window, cx: &App) -> Self {
        Self {
            listed: Room::of(window) == Room::Page,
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
            Front::Both => self.search.focus_handle(cx),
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
        window.focus(&self.search.focus_handle(cx), cx);
        cx.notify();
    }

    /// Shows the page chosen, not the list, in a narrow window.
    pub(super) fn show_page(&mut self) {
        self.narrow.listed = false;
    }

    pub(super) fn panel_changed(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.leave_compare(cx);
        let query = self.panel.read(cx).query(cx);
        if self.search.read(cx).value() != query {
            self.search
                .update(cx, |input, cx| input.set_value(query, window, cx));
        }
        cx.notify();
    }

    /// `view`, the dialog's, with what a narrow window adds to it.
    pub(super) fn narrowed(
        &self,
        view: ObservedElement<Stateful<Div>>,
        front: Front,
        cx: &mut Context<'_, Self>,
    ) -> ObservedElement<Stateful<Div>> {
        // In a wide window too: it may have the keyboard as the window widens.
        // Kit’s default close button is anchored to the dialog padding, not
        // the page header. Center both controls on the title’s two-rem line.
        let top = if front == Front::List {
            space::SIBLING
        } else {
            rems(PAGE_REMS)
        };
        let title_button = || h_flex().absolute().top(top).h_8();
        let close = title_button().right_2().child(
            Button::new("close")
                .ghost()
                .icon(Lucide::Close)
                .accessibility_label("Close")
                .on_click(|_, window, cx| window.close_dialog(cx)),
        );
        let view = view
            .track_focus(&self.narrow.focus)
            .relative()
            .overflow_hidden()
            .child(close);
        let detail = self.detail.as_ref();
        let back_label = detail.map_or("All settings", |d| d.tab().title());
        let left = if front == Front::Both {
            rems(PAGES_REMS) + space::SIBLING
        } else {
            space::SIBLING
        };
        let back = (front != Front::List
            && (detail.is_some() || (front == Front::Page && !self.is_comparing())))
        .then(|| {
            title_button().left(left).child(
                Button::new("settings-back")
                    .ghost()
                    .icon(Lucide::ArrowLeft)
                    .accessibility_label(back_label)
                    .on_click(cx.listener(|this, _, window, cx| {
                        match this.detail.take() {
                            Some(detail) => this.left(&detail, cx),
                            None => this.narrow.listed = true,
                        }
                        this.focus_no_field(window, cx);
                        cx.notify();
                    })),
            )
        });
        view.children(back)
    }
}

#[derive(Clone, Copy)]
pub(super) enum Header {
    Tabs,
    TabsAndTools,
}

/// A page's header with room under the title for [`under_title`].
pub(super) fn header_over_tools(front: Front, rows: Header) -> StyleRefinement {
    let mut header = page_header().pb(rems(match rows {
        Header::Tabs => 2.5,
        Header::TabsAndTools => 5.,
    }));
    if front == Front::Page {
        header = header.pl(rems(BACK_ROOM_REMS));
    }
    header
}

pub(super) enum Heading {
    /// Kit draws the title.
    Page,
    /// The line draws it, with what tells it from another of its name.
    Detail(Option<SharedString>),
}

impl Heading {
    /// The heading of `detail`, or of a page of the list.
    pub(super) fn of(detail: Option<&super::Detail>) -> Self {
        detail.map_or(Self::Page, |detail| Self::Detail(detail.subtitle()))
    }

    pub(super) const fn subtitle(&self) -> Option<&SharedString> {
        match self {
            Self::Page => None,
            Self::Detail(subtitle) => subtitle.as_ref(),
        }
    }
}

/// The line of a page's title, `name`, with `beside` right after it and
/// `action`, if it has one, at its end. Kit gives what is beside a title no
/// more room than it needs, so this lies over the title.
pub(super) fn title_line(
    name: SharedString,
    heading: &Heading,
    beside: Div,
    action: Option<Div>,
    front: Front,
    window: &Window,
    cx: &App,
) -> Div {
    let before = match front {
        Front::Both if matches!(heading, Heading::Detail(_)) => PAGES_REMS + BACK_ROOM_REMS,
        Front::Both => PAGES_REMS + PAGE_REMS,
        Front::List | Front::Page => BACK_ROOM_REMS,
    };
    let across = dialog_size(window, cx).width / window.rem_size() - before - CLOSE_ROOM_REMS;
    let title = div().id("settings-title");
    let (title, subtitle) = match heading {
        Heading::Page => (title.invisible().child(name), None),
        Heading::Detail(subtitle) => {
            // A narrow window has it under the title.
            let subtitle = subtitle.clone().filter(|_| front == Front::Both);
            let title = title.role(Role::Heading).aria_label(name.clone());
            (whole_on_hover(title, name), subtitle)
        }
    };
    h_flex()
        .absolute()
        .left_0()
        .w(rems(across))
        .text_color(cx.theme().foreground)
        .child(title)
        .children(subtitle.map(|text| {
            super::Tone::Muted
                .text(text, cx)
                .min_w_0()
                .truncate()
                .pl(space::SIBLING)
                .font_weight(FontWeight::NORMAL)
        }))
        .child(beside.flex_1().min_w_0())
        // `beside` takes no room here where it lies under the title.
        .children(action.map(Styled::ml_auto))
}

/// `tools`, a page's machine, project and the like, in a row of their own
/// under its title, which has no room beside it for them.
pub(super) fn under_title(tools: Div, front: Front, window: &Window, cx: &App) -> Div {
    let (sidebar, left) = if front == Front::Both {
        (PAGES_REMS, 0.)
    } else {
        (0., PAGE_REMS - BACK_ROOM_REMS)
    };
    let across = dialog_size(window, cx).width / window.rem_size() - 2. * PAGE_REMS - sidebar;
    tools
        .absolute()
        .top(rems(2.25))
        .left(rems(left))
        .w(rems(across))
        .text_sm()
        .font_weight(FontWeight::NORMAL)
}

/// How wide a page's row is in a narrow window, where a control may not fit;
/// `None` in a wide one, whose rows hold every control.
pub(super) fn row_width(window: &Window, cx: &App) -> Option<Pixels> {
    let padding = window.rem_size() * 2. * PAGE_REMS;
    (Room::of(window) == Room::Page).then(|| dialog_size(window, cx).width - padding)
}
