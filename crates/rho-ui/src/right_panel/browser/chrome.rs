//! The browser's chrome above its frame: the tab chips, then back, forward
//! and reload, the address, who drives with Take over or Hand back, and
//! the overflow menu. While the agent drives, only Take over and Close
//! browser act: the rest is read-only until the person takes over.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputEvent, InputState},
    menu::{DropdownMenu as _, PopupMenuItem},
    tab::{Tab, TabBar},
    tag::Tag,
    tooltip::Tooltip,
    v_flex, ActiveTheme as _, Disableable as _, Icon, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, rems, AnyElement, AppContext as _, Context, Entity, Focusable as _,
    InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window,
};
use rho_ui_core::{
    BrowserControlDriver, BrowserDestination, BrowserDriver, BrowserTab, BrowserTabAction,
    SessionBrowser,
};

use super::{takes_address, BrowserSurface};
use crate::design::{space, IconLine, OnIconLine as _, Pill as _, TOOL};

/// Why a control is read-only while the agent drives.
const AGENT_DRIVES: &str = "The agent drives the browser: take it over to use this";

impl BrowserSurface {
    /// The tab chips; while the person drives, each switches to its tab or
    /// closes it, and + opens a new one.
    pub(super) fn chips(
        browser: &SessionBrowser,
        shown: &str,
        window: &Window,
        cx: &Context<'_, Self>,
    ) -> AnyElement {
        let driving = browser.driver == BrowserDriver::User;
        let tabs = browser.tabs.iter().enumerate().map(|(ix, tab)| {
            let mark = if tab.loading {
                gpui_kit::component::spinner::Spinner::new()
                    .xsmall()
                    .into_any_element()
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
        let selected = browser.tabs.iter().position(|tab| tab.tab == shown);
        let ids: Vec<String> = browser.tabs.iter().map(|tab| tab.tab.clone()).collect();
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
                .suffix(new_tab_button(cx))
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
        let nav = |id: &'static str, icon: Lucide, label: &'static str, to: BrowserDestination| {
            Button::new(id)
                .ghost()
                .with_size(TOOL)
                .icon(icon)
                .disabled(!driving || tab.is_none())
                .accessibility_label(label)
                .when(driver == Some(BrowserDriver::Agent), |button| {
                    button.tooltip(AGENT_DRIVES)
                })
                .on_click(cx.listener(move |this, _, _, cx| this.navigate(to.clone(), cx)))
        };
        let back = nav(
            "browser-back",
            Lucide::ArrowLeft,
            "Back",
            BrowserDestination::Back,
        );
        let forward = nav(
            "browser-forward",
            Lucide::ArrowRight,
            "Forward",
            BrowserDestination::Forward,
        );
        let reload = nav(
            "browser-reload",
            Lucide::RotateCw,
            "Reload",
            BrowserDestination::Reload,
        );
        // A person types an address while they drive, to start a browser
        // that isn't running, which takes it over, and while that starts.
        let typed =
            driving || takes_address(self.browser(cx).as_ref()) || self.driving.opening.is_some();
        let address = if typed {
            let url = tab
                .map(|tab| tab.url.clone())
                .or_else(|| self.driving.opening.clone());
            self.url_field(url.as_deref(), window, cx)
        } else {
            Self::address(tab.map(|tab| tab.url.as_str()), driver, line, cx)
        };
        // Only a running browser can be taken over.
        let driver = driver.map(|driver| Self::driver_pill(driver, cx));
        let theme = cx.theme();
        h_flex()
            .flex_shrink_0()
            .gap(space::PART)
            .px(space::SIBLING)
            .py(space::PART)
            .border_b_1()
            .border_color(theme.border)
            .child(back)
            .child(forward)
            .child(reload)
            .child(address)
            .children(driver)
            .child(more_menu(cx))
            .into_any_element()
    }

    /// The tab's address, read-only, saying how to take the browser over
    /// while the agent drives it (`driver`).
    fn address(
        url: Option<&str>,
        driver: Option<BrowserDriver>,
        line: IconLine,
        cx: &Context<'_, Self>,
    ) -> AnyElement {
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
            .min_w_0()
            .h_7()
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
            .when(driver == Some(BrowserDriver::Agent), |this| {
                this.tooltip(|window, cx| Tooltip::new(AGENT_DRIVES).build(window, cx))
            })
            .into_any_element()
    }

    /// The address as a field the person types a URL into, Enter loading
    /// it; a refused one says why under it.
    fn url_field(
        &mut self,
        url: Option<&str>,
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
            .min_w_0()
            .mx(space::PART)
            .child(Input::new(&field).id("browser-url-field").small())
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
    fn url_input(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> Entity<InputState> {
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

    /// Who drives, with Take over or Hand back.
    fn driver_pill(driver: BrowserDriver, cx: &Context<'_, Self>) -> AnyElement {
        let theme = cx.theme();
        let driving = driver == BrowserDriver::User;
        let (pill, who, said) = if driving {
            (Tag::success(), Lucide::User, "You're driving")
        } else {
            (Tag::info(), Lucide::Bot, "Agent driving")
        };
        let switch = if driving {
            Button::new("browser-hand-back")
                .ghost()
                .xsmall()
                .icon(Lucide::Bot)
                .label("Hand back")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.control(BrowserControlDriver::Agent, cx);
                }))
        } else {
            Button::new("browser-take-over")
                .ghost()
                .xsmall()
                .icon(Lucide::Hand)
                .label("Take over")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.control(BrowserControlDriver::User, cx);
                }))
        };
        h_flex()
            .flex_none()
            .gap(space::PART)
            .child(
                pill.pill(theme)
                    .flex_none()
                    .child(Icon::new(who).xsmall())
                    .child(said),
            )
            .child(switch)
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
            .on_click(cx.listener(|this, _, _, cx| this.tab(BrowserTabAction::New, cx)))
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
fn new_tab_button(cx: &Context<'_, BrowserSurface>) -> impl IntoElement {
    Button::new("browser-new-tab")
        .ghost()
        .xsmall()
        .icon(Lucide::Plus)
        .accessibility_label("New tab")
        .tooltip("New tab")
        .on_click(cx.listener(|this, _, _, cx| this.tab(BrowserTabAction::New, cx)))
}

/// The overflow menu: Close browser, whoever drives.
fn more_menu(cx: &Context<'_, BrowserSurface>) -> impl IntoElement {
    let surface = cx.entity().downgrade();
    Button::new("browser-more")
        .ghost()
        .with_size(TOOL)
        .icon(Lucide::EllipsisVertical)
        .accessibility_label("More")
        .dropdown_menu(move |menu, _, _| {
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
