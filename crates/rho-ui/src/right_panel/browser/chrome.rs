//! The toolbar above the browser's page: the address, Take over or Hand
//! back, which says who drives, and the overflow menu. While the person
//! drives, back, forward and reload come before the address, which is a
//! field; in a narrow panel they go into the menu, reload only for a finger.
//! On a phone, a button after the address shows the keyboard for the page.
//! While the agent drives, nothing here acts on the page, so nothing else
//! shows.

use std::{ops::Range, rc::Rc};

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonCustomVariant, ButtonVariants as _},
    h_flex,
    input::{Escape, Input, InputEvent, InputState},
    menu::{DropdownMenu as _, PopupMenuItem},
    tooltip::Tooltip,
    ActiveTheme as _, Disableable as _, Icon, Placement, Sizable as _, Size, StyleSized as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    canvas, div, rems, AnyElement, AnyView, App, AppContext as _, Context, Entity, Focusable as _,
    HighlightStyle, Hsla, InteractiveElement as _, IntoElement, MouseButton, ParentElement as _,
    Pixels, Rems, Role, SharedString, StatefulInteractiveElement as _, Styled as _, StyledText,
    Window,
};
use rho_ui_core::{BrowserDestination, BrowserDriver, BrowserState, BrowserTab};

use super::{takes_address, BrowserSurface};
use crate::{
    design::{space, IconLine, OnIconLine as _, TOOL},
    keys,
};

/// The narrowest the address gets before the toolbar's other parts give
/// way: 120 px, a host such as `widgets.acme.test`.
const ADDRESS_MIN: Rems = Rems(7.5);

/// The widest a tooltip of a cut text gets before it wraps, as a question's
/// in the Agents surface.
const WHOLE_WIDTH: Rems = Rems(24.);

/// The most lines a tooltip of a cut text takes: about 600 characters, room
/// for a long title and address, while a `data:` URL can run to megabytes.
const WHOLE_LINES: usize = 12;

/// How much of the theme's green fills Hand back, at rest, hovered and
/// pressed. Its label is that green too, and falls under WCAG's 4.5 to 1 in
/// Catppuccin Latte from 0.155.
const HAND_BACK_TINTS: [f32; 3] = [0.08, 0.12, 0.15];

/// What the person points with, which the toolbar and tabs are sized for.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Pointing {
    Mouse,
    /// Buttons are 32 px, 8 apart.
    Finger,
}

impl Pointing {
    pub(super) fn of(cx: &App) -> Self {
        if keys::by_touch(cx) {
            Self::Finger
        } else {
            Self::Mouse
        }
    }

    /// The size of a button, and of the address.
    pub(super) fn tool(self) -> Size {
        match self {
            Self::Mouse => TOOL,
            Self::Finger => Size::Medium,
        }
    }

    /// How wide and high [`Self::tool`] is.
    fn side(self) -> Rems {
        match self {
            Self::Mouse => Rems(1.5),
            Self::Finger => Rems(2.),
        }
    }

    /// The gap between the toolbar's controls, and over and under them, as a
    /// finger's tabs are right above.
    fn gap(self) -> Rems {
        match self {
            Self::Mouse => space::PART,
            Self::Finger => space::SIBLING,
        }
    }
}

/// What fits in the toolbar beside the address at its width. Take over or
/// Hand back and the overflow menu always fit: the rest gives way first.
#[derive(Clone, Copy)]
struct Room {
    /// Take over and Hand back have their labels, not only their icons.
    label: bool,
    /// How many of [`STEPS`] are in the overflow menu, from the first on.
    in_menu: usize,
}

impl Room {
    /// The switch's padding and border beside its label.
    const LABEL_EXTRA: Rems = Rems(1.125);

    /// What gives way for a mouse, in turn: the label, which its tooltip has.
    const FOR_MOUSE: [Self; 3] = [Self::labelled(0), Self::icon(0), Self::icon(2)];
    /// For a finger, the label goes last: no pointer rests on the icon to
    /// read it, and holding a finger there presses it.
    const FOR_FINGER: [Self; 4] = [
        Self::labelled(0),
        Self::labelled(2),
        Self::labelled(3),
        Self::icon(3),
    ];

    const fn labelled(in_menu: usize) -> Self {
        Self {
            label: true,
            in_menu,
        }
    }

    const fn icon(in_menu: usize) -> Self {
        Self {
            label: false,
            in_menu,
        }
    }

    /// The room a toolbar `width` wide has while `driver` drives with
    /// `pointing`, its switch's label `label` wide, at `rem` pixels a rem.
    fn of(
        width: Pixels,
        driver: Option<BrowserDriver>,
        label: Pixels,
        pointing: Pointing,
        rem: Pixels,
    ) -> Self {
        let driving = driver == Some(BrowserDriver::User);
        let each = pointing.side() + pointing.gap();
        // The padding, the address with its wider gaps, and the menu.
        let least = space::SIBLING * 2. + ADDRESS_MIN + space::SIBLING + each;
        let always = match pointing {
            _ if !driving => Rems::ZERO,
            // The address is set off from what is before it.
            Pointing::Mouse => space::PART,
            // The keyboard's button.
            Pointing::Finger => each,
        };
        let fits = |room: &&Self| {
            let steps = if driving { &STEPS[room.in_menu..] } else { &[] };
            let steps = steps.iter().fold(Rems::ZERO, |width, _| width + each);
            let switch = if room.label {
                Self::LABEL_EXTRA.to_pixels(rem) + label
            } else {
                pointing.side().to_pixels(rem)
            };
            width >= (least + always + steps).to_pixels(rem) + switch
        };
        let (rooms, narrowest): (&[Self], Self) = match pointing {
            Pointing::Mouse => (&Self::FOR_MOUSE, Self::FOR_MOUSE[2]),
            Pointing::Finger => (&Self::FOR_FINGER, Self::FOR_FINGER[3]),
        };
        rooms.iter().find(fits).copied().unwrap_or(narrowest)
    }
}

/// How wide `text` draws on the switch or a tab: the UI font at
/// `text_xs`, an xsmall button's. Measured, not a constant: the font is the
/// user's choice.
pub(super) fn text_width(text: &str, window: &Window) -> Pixels {
    let text = SharedString::from(text.replace('\n', " "));
    let run = window.text_style().to_run(text.len());
    let size = rems(0.75).to_pixels(window.rem_size());
    window
        .text_system()
        .shape_line(text, size, &[run], None)
        .width
        .ceil()
}

/// The button that says who drives, handing the browser to the other. Its
/// icon is who it hands it to: the person's pointer, or the agent.
#[derive(Clone, Copy)]
struct Switch {
    driver: BrowserDriver,
    id: &'static str,
    icon: Lucide,
    label: &'static str,
}

impl Switch {
    /// While the person drives, Hand back; while the agent does, Take over.
    fn of(driver: BrowserDriver) -> Self {
        let (id, icon, label) = if driver == BrowserDriver::User {
            ("browser-hand-back", Lucide::Bot, "Hand back")
        } else {
            ("browser-take-over", Lucide::MousePointer2, "Take over")
        };
        Self {
            driver,
            id,
            icon,
            label,
        }
    }
}

/// Back, forward or reload, in the toolbar or its overflow menu.
struct Step {
    id: &'static str,
    icon: Lucide,
    label: &'static str,
    to: BrowserDestination,
}

static STEPS: [Step; 3] = [
    Step {
        id: "browser-back",
        icon: Lucide::ArrowLeft,
        label: "Back",
        to: BrowserDestination::Back,
    },
    Step {
        id: "browser-forward",
        icon: Lucide::ArrowRight,
        label: "Forward",
        to: BrowserDestination::Forward,
    },
    Step {
        id: "browser-reload",
        icon: Lucide::RotateCw,
        label: "Reload",
        to: BrowserDestination::Reload,
    },
];

#[cfg(test)]
impl BrowserSurface {
    /// The narrowest the address gets while everything shows.
    pub(crate) const ADDRESS_MIN: Rems = ADDRESS_MIN;

    /// What of the theme's green Hand back's label is drawn on.
    pub(crate) const HAND_BACK_TINTS: [f32; 3] = HAND_BACK_TINTS;
}

impl BrowserSurface {
    /// The tab's address, who drives the browser if it runs (`driver`), and
    /// the overflow menu; while the person drives, back, forward and reload
    /// before them. It is drawn on `ground`.
    pub(super) fn toolbar(
        &mut self,
        tab: Option<&BrowserTab>,
        driver: Option<BrowserDriver>,
        ground: Hsla,
        line: IconLine,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> AnyElement {
        let driving = driver == Some(BrowserDriver::User);
        let connected = self.down(cx).is_none();
        let switch = driver.map(Switch::of);
        let rem = window.rem_size();
        let pointing = Pointing::of(cx);
        let label = switch.map_or(Pixels::ZERO, |switch| text_width(switch.label, window));
        let room = self.width.get().map_or(Room::FOR_MOUSE[0], |width| {
            Room::of(width, driver, label, pointing, rem)
        });
        // They act on a tab.
        let steps_act = tab.is_some() && connected;
        let (in_menu, shown) = if driving {
            STEPS.split_at(room.in_menu)
        } else {
            Default::default()
        };
        let steps = shown
            .iter()
            .map(|step| {
                Self::step_button(step, cx)
                    .with_size(pointing.tool())
                    .disabled(!steps_act)
            })
            .collect::<Vec<_>>();
        let address = self.address_part(tab, driver, ground, line, window, cx);
        let switch = switch.map(|switch| {
            Self::driver_switch(switch, room, cx)
                .h(pointing.side())
                .min_w(pointing.side())
                .disabled(!connected)
        });
        let keyboard = (driving && pointing == Pointing::Finger)
            .then(|| self.keyboard_button(cx).disabled(!steps_act));
        // Nothing in it acts on a browser that isn't there.
        let runs = self.browser(cx).is_some_and(|browser| {
            matches!(
                browser.state,
                BrowserState::Running | BrowserState::Starting
            )
        });
        let menu = runs.then(|| {
            let items = MenuItems {
                connected,
                steps: in_menu,
                steps_act,
                new_tab: driving.then_some(self.driving.new_tab.is_none()),
            };
            more_menu(items, cx)
        });
        let (width, entity) = (Rc::clone(&self.width), cx.entity().downgrade());
        let measure = canvas(
            move |bounds, _, cx| {
                if width.replace(Some(bounds.size.width)) != Some(bounds.size.width) {
                    cx.defer(move |cx| {
                        let _ = entity.update(cx, |_, cx| cx.notify());
                    });
                }
            },
            |_, (), _, _| {},
        )
        .absolute()
        .inset_0();
        h_flex()
            .id("browser-toolbar")
            .test_support()
            .relative()
            .flex_shrink_0()
            .gap(pointing.gap())
            .px(space::SIBLING)
            .py(pointing.gap())
            .border_b_1()
            .border_color(cx.theme().border)
            .bg(ground)
            .child(measure)
            .children(steps)
            .child(address)
            .children(keyboard)
            .children(switch)
            .children(menu)
            .into_any_element()
    }

    /// Takes `step` in the tab on screen.
    fn step_button(step: &'static Step, cx: &Context<'_, Self>) -> Button {
        Button::new(step.id)
            .ghost()
            .icon(step.icon)
            .accessibility_label(step.label)
            .tooltip(step.label)
            .tooltip_placement(Placement::Bottom)
            .on_click(cx.listener(move |this, _, _, cx| this.navigate(step.to.clone(), cx)))
    }

    /// The address in the toolbar, which takes the room that the rest leaves.
    /// A person types one while they drive, to start a browser that isn't
    /// running, which takes it over, and while that starts.
    fn address_part(
        &mut self,
        tab: Option<&BrowserTab>,
        driver: Option<BrowserDriver>,
        ground: Hsla,
        line: IconLine,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> AnyElement {
        let driving = driver == Some(BrowserDriver::User);
        let typed =
            driving || takes_address(self.browser(cx).as_ref()) || self.driving.opening.is_some();
        let address = if typed {
            let url = tab
                .map(|tab| tab.url.clone())
                .or_else(|| self.driving.opening.clone())
                .or_else(|| self.driving.typed_for_new_tab());
            self.url_field(url, ground, line, window, cx)
        } else {
            let url = tab.map_or_default(|tab| tab.url.as_str());
            address(url, line, cx.theme().foreground, cx)
                .border_color(gpui_kit::transparent_black())
                .into_any_element()
        };
        div()
            .flex_1()
            .min_w_0()
            .when(Pointing::of(cx) == Pointing::Mouse, |address| {
                address
                    .when(driving, |address| address.ml(space::PART))
                    .when(driver.is_some(), |address| address.mr(space::PART))
            })
            .child(address)
            .into_any_element()
    }

    /// The address as a field the person types a URL into, Enter loading
    /// it. Until it is focused, it reads as the agent's does, over the
    /// field: Kit's cuts a long text mid-letter, in one color. Focusing it
    /// selects the whole URL. It shows the URL last entered while that is
    /// asked for or refused, else `own`, the page's: Esc puts that back, and
    /// gives the page the keyboard.
    fn url_field(
        &mut self,
        own: Option<String>,
        ground: Hsla,
        line: IconLine,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> AnyElement {
        let field = self.url_input(window, cx);
        let connected = self.down(cx).is_none();
        let typing = field.focus_handle(cx).is_focused(window);
        // A new tab's address is empty, ready to type in.
        let own = own.filter(|url| url != BLANK).unwrap_or_default();
        let own = SharedString::from(own);
        let url = (self.driving.entered.as_ref())
            .map_or_else(|| own.clone(), |entered| entered.url().to_owned().into());
        if !typing && field.read(cx).value() != url {
            field.update(cx, |field, cx| field.set_value(url.clone(), window, cx));
        }
        // Here, not on the field's Focus event, which comes again as the
        // window gets the focus back, amid an edit.
        if typing && !self.url_typing {
            field.update(cx, |field, cx| field.select_all(window, cx));
        }
        self.url_typing = typing;
        let theme = cx.theme();
        // Its host stands out no more while it can't be typed in.
        let host = if connected {
            theme.foreground
        } else {
            theme.muted_foreground
        };
        let at_rest = (!typing && !url.is_empty()).then(|| {
            address(&url, line, host, cx)
                .absolute()
                .inset_0()
                .border_color(theme.input)
                .bg(ground.blend(theme.input_background()))
                .occlude()
                .when(connected, |address| {
                    address
                        .cursor_text()
                        .on_click(cx.listener(|this, _, window, cx| this.type_url(window, cx)))
                        // The field's own menu comes once it has the
                        // keyboard.
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(|this, _, window, cx| this.type_url(window, cx)),
                        )
                })
        });
        div()
            .relative()
            .capture_action(cx.listener(move |this, _: &Escape, window, cx| {
                this.leave_url(&own, window, cx);
            }))
            .child(
                Input::new(&field)
                    .id("browser-url-field")
                    .aria_label("Address")
                    .disabled(!connected)
                    .with_size(Pointing::of(cx).tool())
                    .text_xs(),
            )
            .children(at_rest)
            .into_any_element()
    }

    /// Gives the address the keyboard, to type a URL.
    pub(super) fn type_url(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let field = self.url_input(window, cx);
        window.focus(&field.focus_handle(cx), cx);
        if keys::by_touch(cx) {
            // GPUI asks for it only as the first field gets the focus, and an
            // iPhone shows it only within the tap.
            window.request_virtual_keyboard();
        }
    }

    /// Leaves the address as it was, at `url`, for the page.
    fn leave_url(&mut self, url: &SharedString, window: &mut Window, cx: &mut Context<'_, Self>) {
        cx.stop_propagation();
        self.driving.entered = None;
        cx.notify();
        let field = self.url_input(window, cx);
        field.update(cx, |field, cx| {
            field.set_value(url.clone(), window, cx);
            field.select_all(window, cx);
        });
        if self.driving(cx) {
            window.focus(&self.driving.focus, cx);
        }
    }

    /// The field [`Self::url_field`] shows, made the first time.
    pub(super) fn url_input(
        &mut self,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Entity<InputState> {
        if let Some(field) = &self.url {
            return field.clone();
        }
        let field = cx.new(|cx| InputState::new(window, cx).placeholder("Enter address"));
        let typed = cx.subscribe_in(
            &field,
            window,
            |this, field, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { .. } => {
                    let url = field.read(cx).value().to_string();
                    // Kit's field says Enter while disabled too.
                    if !url.trim().is_empty() && this.down(cx).is_none() {
                        this.enter_url(url, cx);
                        window.focus(&this.driving.focus, cx);
                    }
                }
                // The refusal was of what it said before.
                InputEvent::Change => this.forget_url_refusal(cx),
                InputEvent::Focus => cx.notify(),
                InputEvent::Blur => {
                    // It shows the tab's own address again. One whose
                    // window alone lost the keyboard keeps what was
                    // typed.
                    if !field.focus_handle(cx).is_focused(window) {
                        this.forget_url_refusal(cx);
                    }
                    cx.notify();
                }
            },
        );
        self.url = Some(field.clone());
        self.url_typed = Some(typed);
        field
    }

    /// `switch`, with its label if there is `room`, else its icon. Hand
    /// back is the toolbar's one color, the ring's: the person has the page.
    fn driver_switch(switch: Switch, room: Room, cx: &Context<'_, Self>) -> Button {
        let button = Button::new(switch.id)
            .xsmall()
            .flex_none()
            .map(|button| {
                if room.label {
                    button.label(switch.label).px(space::SIBLING)
                } else {
                    button
                        .icon(switch.icon)
                        .tooltip(switch.label)
                        .tooltip_placement(Placement::Bottom)
                }
            })
            .accessibility_label(switch.label);
        if switch.driver == BrowserDriver::User {
            // Kit's outlined success button, but for its hovered and pressed
            // fills, on which its label is too faint. Kit fills a button at
            // rest with a fifth of its color.
            let green = cx.theme().success;
            let [rest, hovered, pressed] = HAND_BACK_TINTS;
            button
                .custom(
                    ButtonCustomVariant::new(cx)
                        .color(green.opacity(rest * 5.))
                        .foreground(green)
                        .hover(green.opacity(hovered))
                        .active(green.opacity(pressed)),
                )
                .border_1()
                .on_click(cx.listener(|this, _, _, cx| this.hand_back(cx)))
        } else {
            button
                .outline()
                .on_click(cx.listener(|this, _, _, cx| this.take_over(cx)))
        }
    }
}

/// A tooltip of `text`, which its element cuts or leaves out.
pub(super) fn whole(
    text: impl Into<SharedString>,
) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let text = text.into();
    crate::tooltip::unless_menu(move || {
        Tooltip::new(text.clone())
            .max_w(WHOLE_WIDTH)
            .line_clamp(WHOLE_LINES)
            .text_ellipsis()
    })
}

/// The page a new tab opens on.
const BLANK: &str = "about:blank";

/// `url` as the toolbar reads it, and where its host is in that: without
/// `https://`, which goes without saying, though `http://` doesn't, and
/// without a bare host's trailing slash. A URL of no web page is all host.
fn read_as(url: &str) -> (&str, Range<usize>) {
    let (text, start) = match url.strip_prefix("https://") {
        Some(rest) => (rest, 0),
        None if url.starts_with("http://") => (url, "http://".len()),
        None => return (url, 0..url.len()),
    };
    let end = text[start..]
        .find(['/', '?', '#'])
        .map_or(text.len(), |at| start + at);
    // What comes before an @ is a name, which can pose as a host.
    let host = text[start..end]
        .rfind('@')
        .map_or(start, |at| start + at + 1);
    let text = if &text[end..] == "/" {
        &text[..end]
    } else {
        text
    };
    (text, host..end)
}

/// The address `url`, its host standing out in `bright`, in a box the size
/// and inset of the field's, so the two read the same: an ellipsis ends one
/// too long, and its tooltip has the whole.
fn address(
    url: &str,
    line: IconLine,
    bright: Hsla,
    cx: &App,
) -> impl gpui_kit::StatefulInteractiveElement + gpui_kit::Styled + IntoElement + use<> {
    let theme = cx.theme();
    let tool = Pointing::of(cx).tool();
    let (text, host) = read_as(url);
    let text = SharedString::from(text.to_owned());
    let named = if text.is_empty() {
        SharedString::from("Address")
    } else {
        SharedString::from(format!("Address: {text}"))
    };
    let url = SharedString::from(url.to_owned());
    let bright = HighlightStyle {
        color: Some(bright),
        ..HighlightStyle::default()
    };
    h_flex()
        .id("browser-url")
        .test_support()
        .role(Role::Label)
        .aria_label(named)
        .input_h(tool)
        .input_px(tool)
        .rounded(theme.radius)
        .border_1()
        .text_color(theme.muted_foreground)
        .when(!url.is_empty(), |address| address.tooltip(whole(url)))
        .child(
            div()
                .min_w_0()
                .truncate()
                .on_icon_line(line)
                .child(StyledText::new(text).with_highlights([(host, bright)])),
        )
}

/// What the overflow menu has besides Close browser, each if the person
/// drives, and whether it acts.
#[derive(Clone, Copy)]
struct MenuItems {
    /// Whether the menu opens: none of it acts while the connection is down.
    connected: bool,
    /// What the toolbar has no room for, and whether it acts.
    steps: &'static [Step],
    steps_act: bool,
    new_tab: Option<bool>,
}

/// The overflow menu: `items`, then Close browser, whoever drives.
fn more_menu(items: MenuItems, cx: &Context<'_, BrowserSurface>) -> impl IntoElement {
    let surface = cx.entity().downgrade();
    Button::new("browser-more")
        .ghost()
        .with_size(Pointing::of(cx).tool())
        .icon(Lucide::EllipsisVertical)
        .disabled(!items.connected)
        .accessibility_label("More")
        .tooltip("More")
        .tooltip_placement(Placement::Bottom)
        .dropdown_menu(move |menu, _, _| {
            let menu = items.steps.iter().fold(menu, |menu, step| {
                let surface = surface.clone();
                menu.item(
                    PopupMenuItem::new(step.label)
                        .icon(Icon::new(step.icon))
                        .disabled(!items.steps_act)
                        .on_click(move |_, _, cx| {
                            let _ = surface.update(cx, |this, cx| {
                                this.while_connected(cx, |this, cx| {
                                    this.navigate(step.to.clone(), cx);
                                });
                            });
                        }),
                )
            });
            let menu = match items.new_tab {
                Some(act) => {
                    let surface = surface.clone();
                    menu.item(
                        PopupMenuItem::new("New tab")
                            .icon(Icon::new(Lucide::Plus))
                            .disabled(!act)
                            .on_click(move |_, window, cx| {
                                let _ = surface.update(cx, |this, cx| {
                                    this.while_connected(cx, |this, cx| this.open_tab(window, cx));
                                });
                            }),
                    )
                    .separator()
                }
                None => menu,
            };
            let surface = surface.clone();
            menu.item(
                PopupMenuItem::new("Close browser")
                    .icon(Icon::new(Lucide::X))
                    .on_click(move |_, _, cx| {
                        let _ = surface.update(cx, |this, cx| {
                            this.while_connected(cx, BrowserSurface::close_browser);
                        });
                    }),
            )
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// For a finger, back and forward go into the menu, then reload, and
    /// only then does Hand back lose its label.
    #[test]
    fn a_finger_loses_the_label_last() {
        let rem = Pixels::from(16.);
        let mut rooms = Vec::new();
        for width in (15_u8..=30).rev() {
            let room = Room::of(
                Rems(f32::from(width)).to_pixels(rem),
                Some(BrowserDriver::User),
                Rems(4.).to_pixels(rem),
                Pointing::Finger,
                rem,
            );
            rooms.push((room.label, room.in_menu));
        }
        rooms.dedup();
        assert_eq!(rooms, [(true, 0), (true, 2), (true, 3), (false, 3)]);
    }

    /// The part that stands out is the host the page comes from, whatever
    /// the rest of the URL poses as.
    #[test]
    fn an_address_shows_its_host() {
        for (url, text, host) in [
            ("https://a.test/", "a.test", "a.test"),
            ("https://a.test/docs/", "a.test/docs/", "a.test"),
            ("http://a.test/x", "http://a.test/x", "a.test"),
            (
                "http://localhost:3000/x",
                "http://localhost:3000/x",
                "localhost:3000",
            ),
            ("https://a.test?q=/b.test", "a.test?q=/b.test", "a.test"),
            ("https://a.test#@b.test", "a.test#@b.test", "a.test"),
            (
                "https://good.test@evil.test/x",
                "good.test@evil.test/x",
                "evil.test",
            ),
            ("about:blank", "about:blank", "about:blank"),
            ("data:text/html,a", "data:text/html,a", "data:text/html,a"),
        ] {
            let (read, at) = read_as(url);
            assert_eq!((read, &read[at]), (text, host), "{url}");
        }
    }
}
