//! The sidebar and the right panel give way to the main pane in a window too
//! narrow for all three, so the pane keeps [`MIN_PANE_REMS`]. The panel
//! first shrinks to its narrowest ([`crate::right_panel`]). Then the sidebar
//! collapses to its rail, which keeps its buttons and its marks of the
//! sessions that wait or work, and only then does the panel hide, its
//! surface gone from view whole. Each layout takes the way that pushes out
//! least, so widening the window brings back what narrowing pushed out.
//!
//! The user's own choices win over the pane's room: what they collapsed
//! stays collapsed, and what they open in a window too narrow for it stays
//! open until the window narrows again, or until the window would keep it
//! open anyway, as when they close the other side.
//!
//! In a narrow window, and on a phone however it is held ([`Room::Page`]),
//! none of this applies: both sides are shut, the sidebar with no rail, and
//! one the user opens lies over the page. That is kept apart from what they
//! chose in a wider window, and never saved.

use gpui_kit::component::{notification::NotificationSettings, ActiveTheme as _, Theme};
use gpui_kit::{px, rems, size, App, Pixels, Rems, Size, Window};

use crate::keys::in_page;
use crate::motion::{Pace, Toward};
use crate::right_panel::MIN_PANE_REMS;

/// The narrowest the desktop's window goes, unless a tiling desktop makes it
/// narrower; a browser's goes to a phone's.
#[expect(
    clippy::disallowed_methods,
    reason = "a window's size is the platform's, in pixels"
)]
pub(crate) const DESKTOP_LEAST: Pixels = px(720.);

/// The most a phone's screen measures across its short side, in CSS pixels:
/// the largest phones are about 480 and the smallest tablets about 600.
const PHONE_SIDE: i32 = 540;

/// What the sidebar over the page leaves of it, to press to shut it.
#[expect(
    clippy::disallowed_methods,
    reason = "a finger's width doesn't follow the UI scale"
)]
const BESIDE: Pixels = px(48.);

/// What a window has room for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Room {
    /// The page, and the sides beside it as far as they fit.
    Sides,
    /// The page alone: a narrow window's and a phone's, where a side lies
    /// over it.
    Page,
}

impl Room {
    pub(crate) fn of(window: &Window) -> Self {
        Self::fitting(window.viewport_size().width, Screen::here)
    }

    /// What a window `width` wide has room for on `screen`. A phone held on
    /// its side is wide enough for the sides, and too short for them.
    fn fitting(width: Pixels, screen: impl FnOnce() -> Option<Screen>) -> Self {
        if width < DESKTOP_LEAST || screen().is_some_and(Screen::is_phone) {
            Self::Page
        } else {
            Self::Sides
        }
    }
}

/// The screen of the device whose browser shows the page.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Screen {
    /// Its short side, in CSS pixels: the same whichever way the
    /// device is held, and while its on-screen keyboard leaves the window
    /// a strip.
    short_side: i32,
    /// Whether the device is mostly used with fingers ([`crate::keys::by_finger`]).
    by_finger: bool,
}

impl Screen {
    #[cfg(target_family = "wasm")]
    pub(crate) fn here() -> Option<Self> {
        let screen = web_sys::window()?.screen().ok()?;
        Some(Self {
            short_side: screen.width().ok()?.min(screen.height().ok()?),
            by_finger: crate::keys::by_finger(),
        })
    }

    /// The desktop app runs in no browser.
    #[cfg(all(not(target_family = "wasm"), not(test)))]
    fn here() -> Option<Self> {
        None
    }

    #[cfg(test)]
    fn here() -> Option<Self> {
        on_phone::SCREEN.get()
    }

    pub(crate) fn is_phone(self) -> bool {
        self.by_finger && self.short_side <= PHONE_SIDE
    }
}

#[cfg(test)]
pub(crate) mod on_phone {
    use std::cell::Cell;

    use super::Screen;

    thread_local! {
        pub(super) static SCREEN: Cell<Option<Screen>> = const { Cell::new(None) };
    }

    /// Has a headless test's app run on a phone, until this is dropped.
    #[must_use]
    pub(crate) struct OnPhone(());

    impl OnPhone {
        pub(crate) fn new() -> Self {
            SCREEN.set(Some(Screen {
                short_side: 402,
                by_finger: true,
            }));
            Self(())
        }
    }

    impl Drop for OnPhone {
        fn drop(&mut self) {
            SCREEN.set(None);
        }
    }
}

/// How wide the sidebar lies over the page: all but [`BESIDE`], up to `most`
/// rems.
pub(crate) fn over_width(most: f32, window: &Window) -> Rems {
    let room = window.viewport_size().width - BESIDE;
    rems((room / window.rem_size()).min(most))
}

/// Under this a phone's page is short: held on its side, or upright above its
/// keyboard. The smallest phone's whole page upright, 35.5 rem, is not.
const SHORT: Rems = Rems(32.);

/// The most a phone's keyboard leaves of a page held on its side.
const STRIP: Rems = Rems(14.);

/// Whether `window` is a phone's page held on its side, or upright above its
/// keyboard: too short for what is laid out for a whole page upright. The one
/// rule for a short page.
pub(crate) fn is_short(window: &Window) -> bool {
    Room::of(window) == Room::Page
        && window.viewport_size().height < SHORT.to_pixels(window.rem_size())
}

/// Whether a phone's keyboard leaves `window` a strip: room for what is typed
/// in, or for a question and its buttons, and nothing around them.
pub(crate) fn is_strip(window: &Window) -> bool {
    Room::of(window) == Room::Page
        && window.viewport_size().height < STRIP.to_pixels(window.rem_size())
}

/// Under this a phone's page has little room beside the message. The smallest
/// phone held upright is over [`STRIP`], with 14.25 rem above its keyboard.
const LOW: Rems = Rems(18.);

/// Whether a phone's keyboard leaves `window` little room beside the message.
pub(crate) fn is_low(window: &Window) -> bool {
    Room::of(window) == Room::Page
        && window.viewport_size().height < LOW.to_pixels(window.rem_size())
}

/// Whether it is too low for a request that waits and the message under it. On
/// a page under 30 rem wide the request's answers take two rows. A large phone
/// has 27 rem above its keyboard, room for both.
pub(crate) fn is_low_for_request(window: &Window) -> bool {
    let (page, rem) = (window.viewport_size(), window.rem_size());
    let is_narrow = page.width < Rems(30.).to_pixels(rem);
    let is_under = page.height < Rems(24.).to_pixels(rem);
    is_low(window) || (Room::of(window) == Room::Page && is_narrow && is_under)
}

/// Keeps Kit's notices, all of them, where they fit in `window`, which they
/// don't follow themselves: as wide as it has room for, and on a phone's page
/// over the header, clear of the message and of the sidebar's sessions. The
/// desktop's window keeps its own buttons in that header, so there they stay
/// under it.
pub(crate) fn fit_notices(window: &Window, cx: &mut App) {
    let NotificationSettings {
        mut margins,
        width: most,
        ..
    } = NotificationSettings::default();
    let is_page = in_page(cx) && Room::of(window) == Room::Page;
    let is_low = is_page && is_low(window);
    if is_page {
        margins.top = POPUP_CLEAR;
    }
    if is_low {
        margins.left = POPUP_CLEAR;
        margins.right = POPUP_CLEAR;
    }
    let room = window.viewport_size().width - margins.left - margins.right;
    // The wider, the fewer lines it takes of a low page.
    let width = if is_low { room } else { most.min(room) };
    let now = &cx.theme().notification;
    if now.width != width || now.margins != margins {
        Theme::update(cx, |theme| {
            theme.notification.width = width;
            theme.notification.margins = margins;
        });
    }
}

/// What Kit's popups keep clear at each edge of the window.
#[expect(
    clippy::disallowed_methods,
    reason = "Kit's popup margin is a fixed 8 px"
)]
const POPUP_CLEAR: Pixels = px(8.);

/// The most a popup may measure to show whole in `window`.
pub(crate) fn popup_room(window: &Window) -> Size<Pixels> {
    let clear = POPUP_CLEAR * 2.;
    (window.viewport_size() - size(clear, clear)).max(&Size::default())
}

/// What the user chose of a side, as the window sees it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Choice {
    /// Collapsed or hidden, which the window leaves so.
    Closed,
    /// Open, which the window may push out.
    Open,
    /// Opened since the window last narrowed, which the window keeps open.
    Held,
}

/// A side of the main pane, its widths in rems.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Side {
    /// Its width open, at the narrowest the window may make it.
    pub(crate) open: f32,
    /// Its width collapsed: the sidebar's rail, or nothing for the panel.
    pub(crate) collapsed: f32,
    pub(crate) choice: Choice,
}

impl Side {
    fn width(self, push: Push) -> f32 {
        match (self.choice, push) {
            (Choice::Closed, _) | (_, Push::Pushed) => self.collapsed,
            (Choice::Open | Choice::Held, Push::Kept) => self.open,
        }
    }

    /// The most the window may do to it.
    fn most(self) -> Push {
        match self.choice {
            Choice::Open => Push::Pushed,
            Choice::Closed | Choice::Held => Push::Kept,
        }
    }
}

/// What the window does to a side.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Push {
    /// Laid out as the user left it.
    #[default]
    Kept,
    /// Collapsed, though the user left it open.
    Pushed,
}

/// What the window does to each side.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Pushes {
    pub(crate) sidebar: Push,
    pub(crate) panel: Push,
}

/// What a row `row` rems wide does to `sidebar` and `panel`: the first of
/// pushing out nothing, the sidebar, the panel and both that leaves the main
/// pane its room, of what the window may do; the most it may when none does.
pub(crate) fn push(row: f32, sidebar: Side, panel: Side) -> Pushes {
    use Push::{Kept, Pushed};
    let most = Pushes {
        sidebar: sidebar.most(),
        panel: panel.most(),
    };
    [
        (Kept, Kept),
        (Pushed, Kept),
        (Kept, Pushed),
        (Pushed, Pushed),
    ]
    .into_iter()
    .map(|(sidebar, panel)| Pushes { sidebar, panel })
    .filter(|ways| ways.sidebar <= most.sidebar && ways.panel <= most.panel)
    .find(|ways| row - sidebar.width(ways.sidebar) - panel.width(ways.panel) >= MIN_PANE_REMS)
    .unwrap_or(most)
}

/// Which sides' holds keep nothing open: the window would keep those sides
/// open without them, so they can go, and the side the user opens next
/// wins the room.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Loose {
    pub(crate) sidebar: bool,
    pub(crate) panel: bool,
}

/// The holds of `sidebar` and `panel` in a row `row` rems wide that keep
/// nothing open.
pub(crate) fn loose(row: f32, sidebar: Side, panel: Side) -> Loose {
    let open = |side: Side| Side {
        choice: Choice::Open,
        ..side
    };
    Loose {
        sidebar: sidebar.choice == Choice::Held
            && push(row, open(sidebar), panel).sidebar == Push::Kept,
        panel: panel.choice == Choice::Held && push(row, sidebar, open(panel)).panel == Push::Kept,
    }
}

/// What the window does to a side, beside what the user chose of it, which
/// its layout keeps: never saved, so a side the window pushed out opens
/// again in the next run.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Squeeze {
    push: Push,
    /// Whether the user opened the side since the window last narrowed.
    held: bool,
    /// How the side's last opening or shutting plays.
    pace: Pace,
    /// In a narrow window, whether the side lies open over the page.
    over: Option<Toward>,
}

impl Squeeze {
    /// Whether the side, which the user `left` open or shut, shows.
    pub(crate) fn shows(self, left: Toward) -> bool {
        let toward = match (self.over, self.push) {
            (Some(over), _) => over,
            (None, Push::Kept) => left,
            (None, Push::Pushed) => Toward::Shut,
        };
        toward == Toward::Open
    }

    pub(crate) fn is_page(self) -> bool {
        self.over.is_some()
    }

    /// Whether the side lies open over the page.
    pub(crate) fn is_over(self) -> bool {
        self.over == Some(Toward::Open)
    }

    /// The window has `room`: one that became narrow shuts the side, and one
    /// wide again puts it back as the user left it. Returns whether either
    /// happened.
    pub(crate) fn set_room(&mut self, room: Room) -> bool {
        let changed = self.is_page() != (room == Room::Page);
        if changed {
            self.over = (room == Room::Page).then_some(Toward::Shut);
            self.held = false;
            self.pace = Pace::Jumps;
        }
        changed
    }

    /// Opens or shuts the side over the page, in a narrow window; returns
    /// false in a wider one, where it is the user's choice to save.
    pub(crate) fn turn_over(&mut self, toward: Toward) -> bool {
        if self.is_page() {
            self.over = Some(toward);
            self.pace = Pace::Moves;
        }
        self.is_page()
    }

    /// How the side's last opening or shutting plays: a move the user made,
    /// or a jump the window made.
    pub(crate) fn pace(self) -> Pace {
        self.pace
    }

    /// The choice of a side the user left open.
    pub(crate) fn choice(self) -> Choice {
        if self.held {
            Choice::Held
        } else {
            Choice::Open
        }
    }

    /// Sets what the window does, which plays at `pace` if it changes the
    /// side; returns whether it did.
    pub(crate) fn set(&mut self, push: Push, pace: Pace) -> bool {
        let changed = self.push != push;
        self.push = push;
        if changed {
            self.pace = pace;
        }
        changed
    }

    /// The window narrowed, and may push the side out again; returns whether
    /// it was held.
    pub(crate) fn release(&mut self) -> bool {
        std::mem::take(&mut self.held)
    }

    /// The user opened the side: shown, and held against a narrow window.
    pub(crate) fn opened(&mut self) {
        *self = Self {
            push: Push::Kept,
            held: true,
            ..Self::default()
        };
    }

    /// The user closed the side, which moves shut.
    pub(crate) fn closed(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::px;

    use super::{loose, push, Choice, Loose, Push, Pushes, Room, Screen, Side};

    /// A phone has room for the page alone whichever way it is held; a
    /// tablet and a computer have what the window's width leaves, however
    /// small the computer's screen.
    #[test]
    #[expect(clippy::disallowed_methods, reason = "a window's width is in pixels")]
    fn a_phone_on_its_side_has_room_for_the_page_alone() {
        let screen = |short_side, by_finger| {
            Some(Screen {
                short_side,
                by_finger,
            })
        };
        let cases = [
            // (width, screen) -> room
            (402., screen(402, true), Room::Page),
            (750., screen(402, true), Room::Page),
            (956., screen(440, true), Room::Page),
            (744., screen(744, true), Room::Sides),
            (1133., screen(744, true), Room::Sides),
            (960., screen(600, true), Room::Sides),
            (600., screen(600, true), Room::Page),
            (853., screen(480, false), Room::Sides),
            (750., None, Room::Sides),
            (719., None, Room::Page),
        ];
        for (width, screen, room) in cases {
            assert_eq!(
                Room::fitting(px(width), || screen),
                room,
                "{width} {screen:?}"
            );
        }
    }

    /// The sidebar, `choice`, at `open` rems, with its 3 rem rail.
    fn sidebar(open: f32, choice: Choice) -> Side {
        Side {
            open,
            collapsed: 3.,
            choice,
        }
    }

    /// The panel, `choice`, at its 16 rem narrowest.
    fn panel(choice: Choice) -> Side {
        Side {
            open: 16.,
            collapsed: 0.,
            choice,
        }
    }

    /// The sidebar goes to its rail before the panel hides; the panel alone
    /// goes when that is enough; what the user collapsed stays so, and what
    /// they hold open stays open, though the pane is short.
    #[test]
    fn the_sides_give_way_in_order() {
        use Choice::{Closed, Held, Open};
        use Push::{Kept, Pushed};
        // (row, sidebar, panel) -> (sidebar, panel); 1 rem is 16px.
        let cases = [
            (75., sidebar(18., Open), panel(Open), (Kept, Kept)),
            (56.25, sidebar(18., Open), panel(Open), (Pushed, Kept)),
            (45., sidebar(18., Open), panel(Open), (Pushed, Pushed)),
            (46.875, sidebar(14., Open), panel(Open), (Kept, Pushed)),
            (45., sidebar(18., Closed), panel(Open), (Kept, Pushed)),
            (45., sidebar(18., Open), panel(Held), (Pushed, Kept)),
        ];
        for (row, sidebar, panel, (s, p)) in cases {
            let expected = Pushes {
                sidebar: s,
                panel: p,
            };
            assert_eq!(push(row, sidebar, panel), expected, "{row} {sidebar:?}");
        }
    }

    /// A hold goes once the window would keep its side open without it, so
    /// the side opened next wins: a held sidebar beside a hidden panel, but
    /// not one the panel would push out, nor one in a window too narrow.
    #[test]
    fn a_hold_goes_once_it_keeps_nothing_open() {
        use Choice::{Closed, Held, Open};
        // (row, sidebar, panel) -> (sidebar's hold goes, panel's hold goes).
        let cases = [
            (56.25, sidebar(18., Held), panel(Closed), (true, false)),
            (56.25, sidebar(18., Held), panel(Open), (false, false)),
            (56.25, sidebar(18., Held), panel(Held), (false, false)),
            (75., sidebar(18., Held), panel(Held), (true, true)),
        ];
        for (row, sidebar, panel, (s, p)) in cases {
            let expected = Loose {
                sidebar: s,
                panel: p,
            };
            assert_eq!(loose(row, sidebar, panel), expected, "{row} {sidebar:?}");
        }
    }
}
