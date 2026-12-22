//! The browser's chrome above its frame: the tab chips, then back, forward
//! and reload, the address, Take over or Hand back, which says who drives,
//! and the overflow menu, which takes back and forward in a narrow panel.
//! While the agent drives, only Take over and Close browser act: the rest
//! is read-only until the person takes over.

use std::rc::Rc;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputEvent, InputState},
    menu::{DropdownMenu as _, PopupMenuItem},
    spinner::Spinner,
    tab::{Tab, TabBar},
    v_flex, ActiveTheme as _, Disableable as _, Icon, Sizable as _, StyleSized as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    canvas, div, rems, AnyElement, AppContext as _, Context, Entity, Focusable as _,
    InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Rems, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window,
};
use rho_ui_core::{
    BrowserDestination, BrowserDriver, BrowserTab, BrowserTabAction, SessionBrowser,
};

use super::{takes_address, BrowserSurface};
use crate::design::{space, IconLine, OnIconLine as _, TOOL};

/// The narrowest the address gets, the field or its read-only form, before
/// Take over or Hand back gives up its label: a host such as
/// `widgets.acme.test`.
const ADDRESS_MIN: Rems = Rems(9.);

/// The narrowest the address gets once back and forward give it their
/// room: enough for a short host, and the panel at its narrowest (256 px)
/// still fits it, at 96 px of a 200 px toolbar.
const ADDRESS_NARROW: Rems = Rems(6.);

/// What fits in the toolbar beside the address at its width. Take over or
/// Hand back and the overflow menu always fit: the rest gives way first.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(super) enum Room {
    /// Everything, Take over and Hand back with their labels; also before
    /// the toolbar was laid out.
    #[default]
    Full,
    /// Take over and Hand back as their icons.
    Tight,
    /// Back and forward in the overflow menu too.
    Narrow,
}

impl Room {
    /// The narrowest toolbar with room for all but the switch's label:
    /// back, forward and reload 72 px, the switch's icon alone 20, the menu
    /// 24, the address at [`ADDRESS_MIN`] 144, and the gaps, margins and
    /// padding between 44, so 304 px at the 16 px rem, every part sized in
    /// rems. A new control means measuring again: the toolbar's test fails
    /// when this is short, or over a rem generous.
    const TIGHT: Rems = Rems(19.);
    /// What the switch's label adds to its box beside the label itself:
    /// the button's padding and gap about its icon, past the square box
    /// of its icon alone (Hand back labelled 81 px, alone 20, its label
    /// 57, at the 16 px rem).
    const LABEL_EXTRA: Rems = Rems(0.25);

    /// The room a toolbar `width` wide has, its switch's label `label`
    /// wide, at `rem` pixels a rem.
    fn of(width: Pixels, label: Pixels, rem: Pixels) -> Self {
        let tight = Self::TIGHT.to_pixels(rem);
        if width < tight {
            Self::Narrow
        } else if width < tight + Self::LABEL_EXTRA.to_pixels(rem) + label {
            Self::Tight
        } else {
            Self::Full
        }
    }
}

/// How wide `label` draws on the switch: the UI font at an xsmall
/// button's text size. Measured, not a constant: the font is the user's
/// choice.
fn label_width(label: &'static str, window: &Window) -> Pixels {
    let run = window.text_style().to_run(label.len());
    let size = rems(0.75).to_pixels(window.rem_size());
    window
        .text_system()
        .shape_line(SharedString::new_static(label), size, &[run], None)
        .width
        .ceil()
}

/// The button that says who drives, handing the browser to the other.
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
            ("browser-hand-back", Lucide::User, "Hand back")
        } else {
            ("browser-take-over", Lucide::Bot, "Take over")
        };
        Self {
            driver,
            id,
            icon,
            label,
        }
    }
}

/// Back and forward, in the toolbar or its overflow menu: their ids,
/// icons, labels and where they go.
const STEPS: [(&str, Lucide, &str, BrowserDestination); 2] = [
    (
        "browser-back",
        Lucide::ArrowLeft,
        "Back",
        BrowserDestination::Back,
    ),
    (
        "browser-forward",
        Lucide::ArrowRight,
        "Forward",
        BrowserDestination::Forward,
    ),
];

#[cfg(test)]
impl BrowserSurface {
    /// The narrowest the address gets while back and forward show.
    pub(crate) const ADDRESS_MIN: Rems = ADDRESS_MIN;
}

impl BrowserSurface {
    /// The tab chips, `shown` selected; while the person drives, each
    /// switches to its tab or closes it, and + opens a new one. A new tab
    /// on its way shows last, selected.
    pub(super) fn chips(
        &self,
        browser: &SessionBrowser,
        shown: Option<&str>,
        window: &Window,
        cx: &Context<'_, Self>,
    ) -> AnyElement {
        let driving = browser.driver == BrowserDriver::User;
        let new_tab = self.driving.new_tab.is_some();
        let listed: Vec<&BrowserTab> = browser.tabs.iter().filter(|tab| !self.hides(tab)).collect();
        let spinner = || Spinner::new().xsmall().into_any_element();
        let tabs = listed.iter().enumerate().map(|(ix, tab)| {
            let mark = if self.loads(tab) {
                spinner()
            } else {
                Icon::new(Lucide::Globe).xsmall().into_any_element()
            };
            let close = driving.then(|| {
                let id = tab.tab.clone();
                Button::new(("browser-close-tab", ix))
                    .ghost()
                    .xsmall()
                    .icon(Lucide::X)
                    .accessibility_label("Close tab")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.tab(BrowserTabAction::Close { tab: id.clone() }, cx);
                    }))
            });
            Tab::new()
                .prefix(mark)
                .label(SharedString::from(title(tab).to_owned()))
                .when_some(close, Tab::suffix)
                .disabled(!driving)
        });
        let opening = new_tab.then(|| Tab::new().prefix(spinner()).label("New tab"));
        let tabs = tabs.chain(opening);
        let selected = if new_tab {
            Some(listed.len())
        } else {
            listed
                .iter()
                .position(|tab| Some(tab.tab.as_str()) == shown)
        };
        let ids: Vec<String> = listed.iter().map(|tab| tab.tab.clone()).collect();
        TabBar::new("browser-tabs")
            .folder()
            .small()
            .max_width(rems(13.).to_pixels(window.rem_size()))
            .children(tabs)
            .when_some(selected, TabBar::selected_index)
            .when(driving, |bar| {
                bar.on_click(cx.listener(move |this, ix: &usize, _, cx| {
                    if let Some(tab) = ids.get(*ix) {
                        this.tab(BrowserTabAction::Activate { tab: tab.clone() }, cx);
                    }
                }))
                // One new tab at a time: its answer fills in the chip.
                .suffix(new_tab_button(cx).disabled(new_tab))
            })
            .into_any_element()
    }

    /// Back, forward and reload, the tab's address, who drives the
    /// browser if it runs (`driver`), and the overflow menu.
    pub(super) fn toolbar(
        &mut self,
        tab: Option<&BrowserTab>,
        driver: Option<BrowserDriver>,
        line: IconLine,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> AnyElement {
        let driving = driver == Some(BrowserDriver::User);
        // Back, forward and reload act on a tab the person drives.
        let steps_act = driving && tab.is_some();
        let room = self.toolbar_room.get();
        let nav = |id: &'static str, icon: Lucide, label: &'static str, to: BrowserDestination| {
            Button::new(id)
                .ghost()
                .with_size(TOOL)
                .icon(icon)
                .disabled(!steps_act)
                .accessibility_label(label)
                .on_click(cx.listener(move |this, _, _, cx| this.navigate(to.clone(), cx)))
        };
        let [back, forward] = STEPS.map(|(id, icon, label, to)| nav(id, icon, label, to));
        let reload = nav(
            "browser-reload",
            Lucide::RotateCw,
            "Refresh",
            BrowserDestination::Reload,
        );
        // A person types an address while they drive, to start a browser
        // that isn't running, which takes it over, and while that starts.
        let typed =
            driving || takes_address(self.browser(cx).as_ref()) || self.driving.opening.is_some();
        let min = if room == Room::Narrow {
            ADDRESS_NARROW
        } else {
            ADDRESS_MIN
        };
        let address = if typed {
            let url = tab
                .map(|tab| tab.url.clone())
                .or_else(|| self.driving.opening.clone())
                .or_else(|| self.driving.typed_for_new_tab());
            self.url_field(url.as_deref(), min, window, cx)
        } else {
            Self::address(tab.map(|tab| tab.url.as_str()), min, line, cx)
        };
        // Only a running browser can be taken over.
        let switch = driver.map(Switch::of);
        let driver = switch.map(|switch| Self::driver_switch(switch, room, cx));
        let steps = (room == Room::Narrow).then_some(Steps { act: steps_act });
        let theme = cx.theme();
        let (toolbar_room, entity) = (Rc::clone(&self.toolbar_room), cx.entity().downgrade());
        let rem = window.rem_size();
        let label = switch.map_or(Pixels::ZERO, |switch| label_width(switch.label, window));
        let measure = canvas(
            move |bounds, _, cx| {
                let room = Room::of(bounds.size.width, label, rem);
                if toolbar_room.replace(room) != room {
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
            .gap(space::PART)
            .px(space::SIBLING)
            .py(space::PART)
            .border_b_1()
            .border_color(theme.border)
            .child(measure)
            .when(room != Room::Narrow, |bar| bar.child(back).child(forward))
            .child(reload)
            .child(address)
            .children(driver)
            .child(more_menu(steps, cx))
            .into_any_element()
    }

    /// The tab's address, read-only, as tall as the field that replaces it
    /// while the person drives, so the page's box keeps its size.
    fn address(url: Option<&str>, min: Rems, line: IconLine, cx: &Context<'_, Self>) -> AnyElement {
        let theme = cx.theme();
        let secure = url.is_some_and(|url| url.starts_with("https://"));
        let address = url.map_or_else(
            || SharedString::from("No page"),
            |url| SharedString::from(url.trim_start_matches("https://").to_owned()),
        );
        h_flex()
            .id("browser-url")
            .test_support()
            .aria_label(address.clone())
            .flex_1()
            .min_w(min)
            .input_h(TOOL)
            .mx(space::PART)
            .px(space::SIBLING)
            .gap(space::SIBLING)
            .rounded(theme.radius)
            .border_1()
            .border_color(theme.input)
            .text_color(if url.is_some() {
                theme.foreground
            } else {
                theme.muted_foreground
            })
            .when(secure, |this| {
                this.child(
                    Icon::new(Lucide::Lock)
                        .xsmall()
                        .text_color(theme.muted_foreground),
                )
            })
            .child(div().min_w_0().truncate().on_icon_line(line).child(address))
            .into_any_element()
    }

    /// The address as a field the person types a URL into, Enter loading
    /// it; a refused one says why under it.
    fn url_field(
        &mut self,
        url: Option<&str>,
        min: Rems,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> AnyElement {
        let field = self.url_input(window, cx);
        let typing = field.focus_handle(cx).is_focused(window);
        let url = url.unwrap_or_default();
        if !typing && field.read(cx).value() != url {
            field.update(cx, |field, cx| field.set_value(url.to_owned(), window, cx));
        }
        let theme = cx.theme();
        v_flex()
            .flex_1()
            .min_w(min)
            .mx(space::PART)
            .child(Input::new(&field).id("browser-url-field").with_size(TOOL))
            .when_some(self.driving.url_refused.clone(), |this, why| {
                this.child(
                    div()
                        .id("browser-url-refused")
                        .test_support()
                        .text_xs()
                        .text_color(theme.danger)
                        .child(why),
                )
            })
            .into_any_element()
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
        let field = cx.new(|cx| InputState::new(window, cx).placeholder("Enter a URL"));
        let typed = cx.subscribe_in(&field, window, |this, field, event: &InputEvent, _, cx| {
            if let InputEvent::PressEnter { .. } = event {
                let url = field.read(cx).value().to_string();
                if !url.trim().is_empty() {
                    this.enter_url(url, cx);
                }
            }
        });
        self.url = Some(field.clone());
        self.url_typed = Some(typed);
        field
    }

    /// `switch`, its icon alone in a toolbar short of [`Room::Full`].
    fn driver_switch(switch: Switch, room: Room, cx: &Context<'_, Self>) -> AnyElement {
        let button = Button::new(switch.id)
            .xsmall()
            .flex_none()
            .icon(switch.icon)
            .map(|button| {
                if room == Room::Full {
                    button.label(switch.label)
                } else {
                    button.tooltip(switch.label)
                }
            })
            .accessibility_label(switch.label);
        if switch.driver == BrowserDriver::User {
            button
                .success()
                .on_click(cx.listener(|this, _, _, cx| this.hand_back(cx)))
        } else {
            button
                .info()
                .on_click(cx.listener(|this, _, _, cx| this.take_over(cx)))
        }
        .into_any_element()
    }
}

impl BrowserSurface {
    /// New tab, for the person driving a browser with none open.
    pub(super) fn open_tab_button(cx: &Context<'_, Self>) -> AnyElement {
        Button::new("browser-open-tab")
            .outline()
            .small()
            .icon(Lucide::Plus)
            .label("New tab")
            .on_click(cx.listener(|this, _, window, cx| this.open_tab(window, cx)))
            .into_any_element()
    }
}

/// What a chip calls its tab: its title, else its address.
pub(super) fn title(tab: &BrowserTab) -> &str {
    if tab.title.is_empty() {
        &tab.url
    } else {
        &tab.title
    }
}

/// + after the chips, which opens a tab.
fn new_tab_button(cx: &Context<'_, BrowserSurface>) -> Button {
    Button::new("browser-new-tab")
        .ghost()
        .xsmall()
        .icon(Lucide::Plus)
        .accessibility_label("New tab")
        .tooltip("New tab")
        .on_click(cx.listener(|this, _, window, cx| this.open_tab(window, cx)))
}

/// Back and forward in the overflow menu of a [`Room::Narrow`] toolbar.
#[derive(Clone, Copy)]
struct Steps {
    /// Whether they act, as on a tab the person drives.
    act: bool,
}

/// The overflow menu: back and forward when the toolbar has no room for
/// them (`steps`), and Close browser, whoever drives.
fn more_menu(steps: Option<Steps>, cx: &Context<'_, BrowserSurface>) -> impl IntoElement {
    let surface = cx.entity().downgrade();
    Button::new("browser-more")
        .ghost()
        .with_size(TOOL)
        .icon(Lucide::EllipsisVertical)
        .accessibility_label("More")
        .dropdown_menu(move |menu, _, _| {
            let menu = match steps {
                Some(steps) => STEPS
                    .into_iter()
                    .fold(menu, |menu, (_, icon, label, to)| {
                        let surface = surface.clone();
                        menu.item(
                            PopupMenuItem::new(label)
                                .icon(Icon::new(icon))
                                .disabled(!steps.act)
                                .on_click(move |_, _, cx| {
                                    let to = to.clone();
                                    let _ = surface.update(cx, |this, cx| this.navigate(to, cx));
                                }),
                        )
                    })
                    .separator(),
                None => menu,
            };
            let surface = surface.clone();
            menu.item(
                PopupMenuItem::new("Close browser")
                    .icon(Icon::new(Lucide::X))
                    .on_click(move |_, _, cx| {
                        let _ = surface.update(cx, BrowserSurface::close_browser);
                    }),
            )
        })
}
