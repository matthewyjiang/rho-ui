//! The collapsed sidebar: a rail of buttons in the open sidebar's places.
//! The toggle and Settings stay where they were, New session sits under the
//! toggle, and a machine that isn't connected, a clone that runs, or a
//! session that waits, failed, is Done or works, still shows as an icon.
//! Which [`Layout`] the sidebar has, and how wide it is open, is remembered
//! across runs.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex, v_flex, ActiveTheme as _, Icon, IconName, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Context, InteractiveElement as _, IntoElement, ParentElement as _, Styled as _, Window,
};

use super::{
    elsewhere, new_session_button, settings_button, status_icon, SidebarEvent, SidebarView,
};
use crate::{
    design::{CHROME, PANE_INSET},
    machines::{unreachable_note, Connection, MachineStatus, Presence},
    motion::{Heading, Openness, Pace, Toward},
    rho_install::{Change, Offer},
    session_list::{Busy, Status},
    store::{Key, StateDb},
    window_chrome,
    window_fit::{Choice, Push, Room, Side, Squeeze},
};

/// How much of the sidebar shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Layout {
    /// The whole sidebar.
    #[default]
    Open,
    /// A rail of buttons; see [`SidebarView::render_rail`].
    Rail,
}

/// The rail's width, in rems so it follows the UI scale: one [`CHROME`]
/// button with [`PANE_INSET`] on each side, 8 + 32 + 8 px.
const RAIL_REMS: f32 = 3.;

/// The open sidebar's default width: 288px at the default scale.
pub(super) const DEFAULT_OPEN_REMS: f32 = 18.;

/// The narrowest the open sidebar goes: 224px at the default scale, where
/// the search and filter still share a line, and a hovered row's Snooze
/// and Settle fit beside its workspace.
const MIN_OPEN_REMS: f32 = 14.;

impl Layout {
    fn toggled(self) -> Self {
        match self {
            Layout::Open => Layout::Rail,
            Layout::Rail => Layout::Open,
        }
    }

    fn toward(self) -> Toward {
        match self {
            Layout::Open => Toward::Open,
            Layout::Rail => Toward::Shut,
        }
    }
}

/// The sidebar's [`Layout`] and open width, remembered across runs under
/// [`Key::SidebarLayout`] as `open` or `collapsed`, and
/// [`Key::SidebarWidth`] in rems. A window too narrow for it collapses it
/// for as long as it stays so, unsaved ([`crate::window_fit`]).
#[derive(Debug)]
pub(crate) struct SidebarLayout {
    /// As the user left it.
    current: Layout,
    /// The open sidebar's width in rems, as the user last left it.
    open_width: f32,
    squeeze: Squeeze,
    /// How far open it is drawn, as it opens or shuts.
    openness: Openness,
    db: StateDb,
}

impl SidebarLayout {
    /// Loads the saved layout: open unless it was collapsed, at the default
    /// width unless it was resized.
    pub(crate) fn load(db: &StateDb) -> Self {
        let collapsed = db.get(Key::SidebarLayout).as_deref() == Some("collapsed");
        let open_width = db
            .get(Key::SidebarWidth)
            .and_then(|width| width.parse::<f32>().ok())
            .filter(|width| width.is_finite())
            .unwrap_or(DEFAULT_OPEN_REMS)
            .max(MIN_OPEN_REMS);
        Self {
            current: if collapsed {
                Layout::Rail
            } else {
                Layout::Open
            },
            open_width,
            squeeze: Squeeze::default(),
            openness: Openness::default(),
            db: db.clone(),
        }
    }

    /// As laid out: as the user left it, unless the window collapses it or
    /// is narrow.
    pub(super) fn current(&self) -> Layout {
        if self.squeeze.shows(self.current.toward()) {
            Layout::Open
        } else {
            Layout::Rail
        }
    }

    /// What the window does to it.
    pub(super) fn squeeze(&self) -> Squeeze {
        self.squeeze
    }

    /// See [`Squeeze::set_room`].
    pub(super) fn set_room(&mut self, room: Room) -> bool {
        self.squeeze.set_room(room)
    }

    /// How far open it is drawn, as it opens or shuts, and where it is
    /// headed.
    pub(super) fn openness(&self) -> (Openness, Heading) {
        let toward = self.current().toward();
        let pace = self.squeeze.pace();
        (self.openness.clone(), Heading { toward, pace })
    }

    /// How wide the sidebar is as `layout`, in rems.
    pub(super) fn width_as(&self, layout: Layout) -> f32 {
        match layout {
            Layout::Open => self.open_width,
            Layout::Rail => RAIL_REMS,
        }
    }

    /// Makes the open sidebar `width` rems wide, but no wider than `room`
    /// and never under [`MIN_OPEN_REMS`], as a drag of its edge goes. Saved
    /// by [`Self::save_width`] when the drag ends.
    pub(super) fn resize(&mut self, width: f32, room: f32) {
        self.open_width = width.min(room).max(MIN_OPEN_REMS);
    }

    /// Saves the width a drag left.
    pub(super) fn save_width(&self) {
        self.db.set(Key::SidebarWidth, &self.open_width.to_string());
    }

    /// Puts the open sidebar back to its default width, and saves it.
    pub(super) fn reset_width(&mut self) {
        self.open_width = DEFAULT_OPEN_REMS;
        self.save_width();
    }

    /// The sidebar as [`crate::window_fit`] sees it, never narrower than
    /// `least` rems.
    pub(super) fn side(&self, least: f32) -> Side {
        Side {
            open: self.width_as(Layout::Open).max(least),
            collapsed: self.width_as(Layout::Rail).max(least),
            choice: match self.current {
                Layout::Open => self.squeeze.choice(),
                Layout::Rail => Choice::Closed,
            },
        }
    }

    /// Collapses it for the window, or lets it open again, at `pace`.
    /// Returns whether that changed it.
    pub(super) fn push(&mut self, push: Push, pace: Pace) -> bool {
        self.squeeze.set(push, pace)
    }

    /// The window narrowed: it may collapse the sidebar again.
    pub(super) fn release(&mut self) {
        self.squeeze.release();
    }

    /// Collapses the sidebar as laid out, or opens it, held open against a
    /// narrow window, and saves which. Over the page, it saves nothing.
    pub(super) fn toggle(&mut self) {
        let next = self.current().toggled();
        if self.squeeze.turn_over(next.toward()) {
            return;
        }
        self.current = next;
        match self.current {
            Layout::Open => self.squeeze.opened(),
            Layout::Rail => self.squeeze.closed(),
        }
        let value = match self.current {
            Layout::Open => "open",
            Layout::Rail => "collapsed",
        };
        self.db.set(Key::SidebarLayout, value);
    }
}

impl SidebarView {
    /// The collapsed sidebar. Every button sits on one column at the open
    /// sidebar's inset, so the toggle and Settings don't move when it
    /// collapses, and a second click on the toggle undoes the first. Under
    /// New session, an icon stands for the machines that aren't connected,
    /// one for the clones that run, one for the sessions that wait for a
    /// person, one for those whose turn failed, one for those Done and one
    /// for those working, so collapsing hides neither a lost connection nor
    /// anybody's turn.
    /// On macOS the traffic lights take the top row, and the toggle goes
    /// first under them.
    pub(super) fn render_rail(&self, window: &Window, cx: &Context<'_, Self>) -> impl IntoElement {
        let lights = window_chrome::traffic_light_room(window, cx);
        let under_lights = lights.is_some();
        let top = h_flex().flex_shrink_0().h(super::top_row());
        let top = match lights {
            // The room starts at the window's edge, not at the inset.
            Some(room) => top.mx(-PANE_INSET).child(room),
            None => top.child(toggle_button(Layout::Rail, cx)),
        };
        v_flex()
            .id("sidebar-rail")
            .test_support()
            .size_full()
            .px(PANE_INSET)
            .child(top)
            .child(
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .gap_1()
                    .when(under_lights, |column| {
                        column.child(toggle_button(Layout::Rail, cx))
                    })
                    .child(new_session_button(cx))
                    // Status, not actions: a group of its own.
                    .child(
                        v_flex()
                            .gap_1()
                            .pt_2()
                            .children(self.machines_button(cx))
                            .children(self.clones_button(cx))
                            .children(busy_buttons(self.list.busy(), cx)),
                    ),
            )
            .child(
                v_flex()
                    .gap_1()
                    .flex_shrink_0()
                    .py_2()
                    .child(self.limits_button(cx))
                    .when(!cfg!(target_family = "wasm"), |rail| {
                        rail.child(super::commands_button())
                    })
                    .child(settings_button(cx)),
            )
    }
}

/// How bad it is that a machine isn't connected, as the footer colors it.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Trouble {
    /// It is stopped, or its link is down and dialed again.
    Quiet,
    /// It waits on a restart or an update.
    Outdated,
    /// It can't be reached.
    Unreachable,
}

impl SidebarView {
    /// The rail's stand-in for what the footer says of the machines rho-ui
    /// isn't connected to: which one, or how many, in the color of the
    /// worst. It opens the sidebar, whose footer says why and what to do. A
    /// machine still connecting has yet to fail, one asleep is where it
    /// should be, and one without rho has nothing to connect to, so none of
    /// them shows.
    fn machines_button(&self, cx: &Context<'_, Self>) -> Option<Button> {
        let machines = self.machines.read(cx);
        let installs = self.installs.read(cx);
        let mut lost = Vec::new();
        for (id, status, _) in machines.troubles() {
            let outage = machines.outage(id);
            let trouble = match (Connection::of(Some(status)), status) {
                _ if outage.is_some() => Trouble::Quiet,
                (Connection::Connected | Connection::Connecting, _) => continue,
                (Connection::Outdated, _) | (_, MachineStatus::NotBack(_)) => Trouble::Outdated,
                (Connection::Unreachable, _) => Trouble::Unreachable,
                (Connection::Stopped, _) => Trouble::Quiet,
            };
            // As the footer has it (`render_connection`): what a machine
            // refused is the user's to fix, asleep or not.
            let cant_reach = outage.is_some()
                || matches!(status, MachineStatus::Offline(_) | MachineStatus::Failed(_));
            let asleep = matches!(elsewhere::presence(machines, id, cx), Presence::Asleep(_));
            let without_rho = outage.is_none()
                && matches!(
                    installs.offer(id, cx),
                    Some(Offer::Install | Offer::Changing(Change::Install))
                );
            if (cant_reach && asleep) || without_rho {
                continue;
            }
            lost.push((trouble, id, outage));
        }
        let worst = lost.iter().map(|(trouble, ..)| *trouble).max()?;
        let label = match lost.as_slice() {
            [(_, id, Some(outage))] => {
                outage.line(&machines.label(id), cx.background_executor().now())
            }
            [(_, id, None)] => unreachable_note(machines, id)?,
            several => format!("{} machines aren't connected", several.len()),
        };
        let color = match worst {
            Trouble::Quiet => cx.theme().muted_foreground,
            Trouble::Outdated => cx.theme().warning,
            Trouble::Unreachable => cx.theme().danger,
        };
        let button = Button::new("rail-machines")
            .ghost()
            .with_size(CHROME)
            .icon(Icon::new(Lucide::Unplug).text_color(color))
            .accessibility_label(label.clone())
            .tooltip(label)
            .on_click(cx.listener(|_, _, _, cx| cx.emit(SidebarEvent::ToggleCollapsed)));
        Some(button)
    }
}

impl SidebarView {
    /// The rail's stand-in for the footer's lines of clones that run
    /// ([`Self::render_clones`]): it names the one, or says how many, and
    /// opens the sidebar.
    fn clones_button(&self, cx: &Context<'_, Self>) -> Option<Button> {
        let label = match self.projects.read(cx).clones() {
            [] => return None,
            [clone] => self.clone_line(clone, cx),
            several => format!("Cloning {} projects…", several.len()).into(),
        };
        let muted = cx.theme().muted_foreground;
        let button = Button::new("rail-clones")
            .ghost()
            .with_size(CHROME)
            .icon(Icon::new(Lucide::Download).text_color(muted))
            .accessibility_label(label.clone())
            .tooltip(label)
            .on_click(cx.listener(|_, _, _, cx| cx.emit(SidebarEvent::ToggleCollapsed)));
        Some(button)
    }
}

/// Collapses the sidebar from `layout`, or opens it. Kit's
/// `SidebarToggleButton` takes no tooltip, so this is a Button with its icons.
pub(super) fn toggle_button(layout: Layout, cx: &Context<'_, SidebarView>) -> Button {
    let (icon, label) = match layout {
        Layout::Open => (IconName::PanelLeftClose, "Collapse sidebar"),
        Layout::Rail => (IconName::PanelLeftOpen, "Expand sidebar"),
    };
    Button::new("toggle-sidebar")
        .ghost()
        .with_size(CHROME)
        .icon(icon)
        .accessibility_label(label)
        .tooltip_with_action(label, &crate::ToggleSidebar, Some("RhoApp"))
        .on_click(cx.listener(|_, _, _, cx| cx.emit(SidebarEvent::ToggleCollapsed)))
}

/// The rail's stand-ins for the rows: an icon for the sessions that wait,
/// one for those whose turn failed, one for those Done and one for those
/// working, in their rows' colors. Each says how many in its tooltip and
/// opens the sidebar, which shows which.
fn busy_buttons(busy: Busy, cx: &Context<'_, SidebarView>) -> Vec<Button> {
    let theme = cx.theme();
    [
        (
            "rail-waiting",
            busy.waiting,
            (Icon::new(Lucide::CircleAlert), theme.warning),
            ["needs you", "need you"],
        ),
        (
            "rail-failed",
            busy.failed,
            status_icon(Status::Failed, theme),
            ["failed", "failed"],
        ),
        (
            "rail-done",
            busy.done,
            status_icon(Status::Done, theme),
            ["done", "done"],
        ),
        (
            "rail-working",
            busy.working,
            (Icon::new(Lucide::CircleDashed), theme.muted_foreground),
            ["working", "working"],
        ),
    ]
    .into_iter()
    .filter(|&(_, count, ..)| count > 0)
    .map(|(id, count, (icon, color), [one, many])| {
        let label = if count == 1 {
            format!("1 session {one}")
        } else {
            format!("{count} sessions {many}")
        };
        Button::new(id)
            .ghost()
            .with_size(CHROME)
            .icon(icon.text_color(color))
            .accessibility_label(label.clone())
            .tooltip(label)
            .on_click(cx.listener(|_, _, _, cx| cx.emit(SidebarEvent::ToggleCollapsed)))
    })
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_layout_is_remembered() {
        let db = StateDb::in_memory();
        let mut layout = SidebarLayout::load(&db);
        assert_eq!(layout.current, Layout::Open, "open until collapsed");
        layout.toggle();
        assert_eq!(SidebarLayout::load(&db).current, Layout::Rail);
        layout.toggle();
        assert_eq!(SidebarLayout::load(&db).current, Layout::Open);
    }

    /// A phone shares its settings with the desktop, so what it opens and
    /// shuts over the page is neither saved nor kept in a wider window.
    #[test]
    fn a_narrow_window_keeps_the_layout_as_the_user_left_it() {
        let db = StateDb::in_memory();
        let mut layout = SidebarLayout::load(&db);
        layout.toggle();
        layout.set_room(Room::Page);
        assert_eq!(layout.current(), Layout::Rail, "shut to begin with");
        layout.toggle();
        assert_eq!(layout.current(), Layout::Open, "over the page");
        assert_eq!(SidebarLayout::load(&db).current, Layout::Rail);
        layout.set_room(Room::Sides);
        assert_eq!(layout.current(), Layout::Rail);
    }
}
