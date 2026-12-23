//! The browser's chrome above its page: its tabs, once there are two, then
//! the toolbar: the address, Take over or Hand back, which says who drives,
//! and the overflow menu. While the person drives, back, forward and reload
//! come before the address, which is a field; in a narrow panel back and
//! forward go into the menu. While the agent drives, a tab can be looked at
//! and nothing else acts on the page, so nothing else shows.

use std::{ops::Range, rc::Rc};

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonCustomVariant, ButtonVariants as _},
    h_flex,
    input::{Input, InputEvent, InputState},
    menu::{DropdownMenu as _, PopupMenuItem},
    spinner::Spinner,
    tab::{Tab, TabBar},
    tooltip::Tooltip,
    ActiveTheme as _, Disableable as _, Icon, Placement, Sizable as _, StyleSized as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    canvas, div, rems, AnyElement, AnyView, App, AppContext as _, Context, Entity, Focusable as _,
    HighlightStyle, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Rems,
    Role, SharedString, StatefulInteractiveElement as _, Styled as _, StyledText, Window,
};
use rho_ui_core::{
    BrowserDestination, BrowserDriver, BrowserState, BrowserTab, BrowserTabAction, SessionBrowser,
};

use super::{takes_address, BrowserSurface};
use crate::design::{space, IconLine, OnIconLine as _, TOOL};

/// The narrowest the address gets before the toolbar's other parts give
/// way: 120 px, a host such as `widgets.acme.test`.
const ADDRESS_MIN: Rems = Rems(7.5);

/// The widest a tab gets, and the narrowest before the tabs scroll: 192 px,
/// and 80, five letters beside a mark.
const TAB_MOST: Rems = Rems(12.);
const TAB_LEAST: Rems = Rems(5.);

/// The narrowest a tab has room for a close button when it isn't selected:
/// 128 px.
const TAB_CLOSES: Rems = Rems(8.);

/// What a tab has beside its title: its padding, 16 px and the 4 that the
/// text and rounding may take, the mark before it with its gaps, 20, and
/// the close button after it with its gap, 28.
const TAB_PADDING: Rems = Rems(1.25);
const TAB_MARK: Rems = Rems(1.25);
const TAB_CLOSE: Rems = Rems(1.75);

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

/// What fits in the toolbar beside the address at its width. Take over or
/// Hand back and the overflow menu always fit: the rest gives way first.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Room {
    /// Everything, Take over and Hand back with their labels.
    Full,
    /// Take over and Hand back as their icons.
    Tight,
    /// Back and forward in the overflow menu too.
    Narrow,
}

impl Room {
    /// The toolbar's parts but the switch and the steps, at the 16 px rem:
    /// its padding 16 px, the address at [`ADDRESS_MIN`] 120, the menu 24,
    /// the gaps between them and the switch 12.
    const LEAST: Rems = Rems(3.25 + ADDRESS_MIN.0);
    /// Back, forward and reload, 24 px each, with the gaps after them.
    const STEPS: Rems = Rems(5.5);
    /// The switch's icon alone, 24 px.
    const ICON: Rems = Rems(1.5);
    /// The switch's padding and border beside its label.
    const LABEL_EXTRA: Rems = Rems(1.125);

    /// The room a toolbar `width` wide has while `driver` drives, its
    /// switch's label `label` wide, at `rem` pixels a rem.
    fn of(width: Pixels, driver: Option<BrowserDriver>, label: Pixels, rem: Pixels) -> Self {
        let steps = if driver == Some(BrowserDriver::User) {
            Self::STEPS
        } else {
            Rems::ZERO
        };
        let least = (Self::LEAST + steps).to_pixels(rem);
        if width >= least + Self::LABEL_EXTRA.to_pixels(rem) + label {
            Self::Full
        } else if width >= least + Self::ICON.to_pixels(rem) || steps == Rems::ZERO {
            Self::Tight
        } else {
            Self::Narrow
        }
    }
}

/// How wide `text` draws on the switch or a tab: the UI font at
/// `text_xs`, an xsmall button's. Measured, not a constant: the font is the
/// user's choice.
fn text_width(text: &str, window: &Window) -> Pixels {
    let text = SharedString::from(text.replace('\n', " "));
    let run = window.text_style().to_run(text.len());
    let size = rems(0.75).to_pixels(window.rem_size());
    window
        .text_system()
        .shape_line(text, size, &[run], None)
        .width
        .ceil()
}

/// The widest a tab gets for tabs that need `needs` to share `room`: those
/// that need less than an even share leave the rest to the others.
fn share(room: Pixels, mut needs: Vec<Pixels>) -> Pixels {
    needs.sort_by(|a, b| a.as_f32().total_cmp(&b.as_f32()));
    let mut left = room;
    let count = needs.len();
    for (ix, need) in needs.into_iter().enumerate() {
        let even = left / f32::from(u16::try_from(count - ix).unwrap_or(u16::MAX));
        if need > even {
            return even;
        }
        left -= need;
    }
    Pixels::MAX
}

/// What a tab shows before its title.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mark {
    /// The agent is on it, while the person looks at another.
    Agent,
    Loads,
}

/// Which tabs have a close button.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Closes {
    All,
    /// The selected one: the others are too narrow for it.
    Selected,
    /// The agent drives.
    None,
}

impl Closes {
    fn shows(self, entry: &Entry<'_>) -> bool {
        match self {
            Self::All => true,
            Self::Selected => entry.selected,
            Self::None => false,
        }
    }
}

/// A tab in the row.
struct Entry<'browser> {
    /// None for a new tab the browser doesn't list yet.
    tab: Option<&'browser BrowserTab>,
    title: SharedString,
    selected: bool,
    mark: Option<Mark>,
}

impl Entry<'_> {
    /// How wide the tab is with its title whole.
    fn needs(&self, closes: Closes, window: &Window) -> Pixels {
        let part = |has: bool, width: Rems| if has { width } else { Rems::ZERO };
        let around = TAB_PADDING
            + part(self.mark.is_some(), TAB_MARK)
            + part(self.tab.is_some() && closes.shows(self), TAB_CLOSE);
        text_width(&self.title, window) + around.to_pixels(window.rem_size())
    }

    /// The tab, its title as small as the address under it, cut to fit.
    fn draw(&self) -> Tab {
        let title = self.title.clone();
        let named = match self.mark {
            Some(Mark::Agent) => SharedString::from(format!("{title}, the agent's tab")),
            _ => title.clone(),
        };
        let hover = self.tab.map(|tab| {
            if tab.title.is_empty() {
                named.clone()
            } else {
                SharedString::from(format!("{named}\n{}", tab.url))
            }
        });
        let mark = self.mark.map(|mark| match mark {
            Mark::Agent => div()
                .id("browser-agent-tab")
                .test_support()
                .child(Icon::new(Lucide::Bot).xsmall())
                .into_any_element(),
            Mark::Loads => Spinner::new().xsmall().into_any_element(),
        });
        Tab::new()
            .aria_label(named)
            .child(div().min_w_0().text_xs().truncate().child(title))
            .when_some(hover, |tab, hover| tab.tooltip(whole(hover)))
            .when_some(mark, Tab::prefix)
    }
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

/// The tab last scrolled into view, and what can move it out again: when
/// one of these changes, it is scrolled to anew.
#[derive(PartialEq)]
pub(super) struct Revealed {
    ix: usize,
    /// The tab's id, and whether it loads, as its title comes with its
    /// page; none for a new tab on its way.
    tab: Option<(String, bool)>,
    /// While the person drives, + takes some of the row.
    driver: BrowserDriver,
    /// The row's, as last laid out.
    width: Pixels,
}

#[cfg(test)]
impl BrowserSurface {
    /// The narrowest the address gets while everything shows.
    pub(crate) const ADDRESS_MIN: Rems = ADDRESS_MIN;

    /// What of the theme's green Hand back's label is drawn on.
    pub(crate) const HAND_BACK_TINTS: [f32; 3] = HAND_BACK_TINTS;
}

impl BrowserSurface {
    /// The browser's tabs, `shown` selected, once there are two. While the
    /// person drives, a click switches to a tab, each can be closed, and +
    /// opens one; while the agent does, a click looks at a tab, and leaves
    /// the agent on its own, which is marked. A new tab on its way shows
    /// last, selected. The selected tab is scrolled into view as it changes;
    /// the row stays where the user scrolls it.
    pub(super) fn tabs(
        &mut self,
        browser: &SessionBrowser,
        shown: Option<&str>,
        window: &Window,
        cx: &Context<'_, Self>,
    ) -> Option<AnyElement> {
        let driving = browser.driver == BrowserDriver::User;
        let new_tab = self.driving.new_tab.is_some();
        let listed: Vec<&BrowserTab> = browser.tabs.iter().filter(|tab| !self.hides(tab)).collect();
        if listed.len() + usize::from(new_tab) < 2 {
            self.revealed = None;
            return None;
        }
        let selected = if new_tab {
            Some(listed.len())
        } else {
            listed
                .iter()
                .position(|tab| Some(tab.tab.as_str()) == shown)
        };
        self.reveal(selected, &listed, browser.driver);
        let agent_on = browser.current.as_deref().filter(|_| !driving);
        let mut row: Vec<Entry> = listed
            .iter()
            .enumerate()
            .map(|(ix, tab)| {
                let selected = selected == Some(ix);
                let mark = if !selected && agent_on == Some(tab.tab.as_str()) {
                    Some(Mark::Agent)
                } else {
                    self.loads(tab).then_some(Mark::Loads)
                };
                Entry {
                    tab: Some(tab),
                    title: title(tab).to_owned().into(),
                    selected,
                    mark,
                }
            })
            .collect();
        if new_tab {
            row.push(Entry {
                tab: None,
                title: "New tab".into(),
                selected: true,
                mark: Some(Mark::Loads),
            });
        }
        let (widest, closes) = self.fit(&row, browser.driver, window);
        let tabs = row.iter().enumerate().map(|(ix, entry)| {
            let close = entry
                .tab
                .filter(|_| closes.shows(entry))
                .map(|tab| Self::close_button(ix, tab, cx));
            entry.draw().when_some(close, Tab::suffix)
        });
        let ids: Vec<String> = listed.iter().map(|tab| tab.tab.clone()).collect();
        let current = browser.current.clone();
        Some(
            TabBar::new("browser-tabs")
                .folder()
                .small()
                .max_width(widest)
                .track_scroll(&self.tab_row)
                .children(tabs)
                .when_some(selected, TabBar::selected_index)
                .on_click(cx.listener(move |this, ix: &usize, _, cx| {
                    let Some(tab) = ids.get(*ix).cloned() else {
                        return;
                    };
                    if driving {
                        this.tab(BrowserTabAction::Activate { tab }, cx);
                    } else if current.as_ref() == Some(&tab) {
                        this.follow_agent(cx);
                    } else {
                        this.view_tab(tab, cx);
                    }
                }))
                .when(driving, |bar| {
                    // One new tab at a time: its answer fills in the tab.
                    bar.suffix(
                        div()
                            .flex_none()
                            .pl(space::PART)
                            .pr(space::SIBLING)
                            .child(new_tab_button(cx).disabled(new_tab)),
                    )
                })
                .into_any_element(),
        )
    }

    /// Scrolls the `selected` of the `listed` tabs into view, as it changes.
    fn reveal(&mut self, selected: Option<usize>, listed: &[&BrowserTab], driver: BrowserDriver) {
        let revealed = selected.map(|ix| Revealed {
            ix,
            tab: listed.get(ix).map(|tab| (tab.tab.clone(), self.loads(tab))),
            driver,
            width: self.tab_row.bounds().size.width,
        });
        if self.revealed != revealed {
            if let Some(revealed) = &revealed {
                self.tab_row.scroll_to_item(revealed.ix);
            }
            self.revealed = revealed;
        }
    }

    /// The widest each tab of `row` gets while `driver` drives, and which
    /// of them have a close button.
    fn fit(&self, row: &[Entry<'_>], driver: BrowserDriver, window: &Window) -> (Pixels, Closes) {
        let rem = window.rem_size();
        let room = self.width.get().map_or(Pixels::MAX, |width| {
            // The curves of the end tabs, and + with its margin.
            let ends = Rems(if driver == BrowserDriver::User {
                3.75
            } else {
                0.75
            });
            let gaps = Rems(0.25) * f32::from(u16::try_from(row.len()).unwrap_or(u16::MAX));
            width - (ends + gaps).to_pixels(rem)
        });
        let widest = |closes: Closes| {
            let needs = row.iter().map(|entry| entry.needs(closes, window));
            share(room, needs.collect())
        };
        let (widest, closes) = if driver == BrowserDriver::User {
            let all = widest(Closes::All);
            if all >= TAB_CLOSES.to_pixels(rem) {
                (all, Closes::All)
            } else {
                (widest(Closes::Selected), Closes::Selected)
            }
        } else {
            (widest(Closes::None), Closes::None)
        };
        let widest = widest.clamp(TAB_LEAST.to_pixels(rem), TAB_MOST.to_pixels(rem));
        (widest, closes)
    }

    /// The button that closes `tab`, the row's `ix`th.
    fn close_button(ix: usize, tab: &BrowserTab, cx: &Context<'_, Self>) -> Button {
        let id = tab.tab.clone();
        Button::new(("browser-close-tab", ix))
            .ghost()
            .xsmall()
            .size_6()
            .icon(Lucide::X)
            .accessibility_label(format!("Close {}", title(tab)))
            .tooltip("Close tab")
            // Below, it would cover the toolbar.
            .tooltip_placement(Placement::Left)
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.tab(BrowserTabAction::Close { tab: id.clone() }, cx);
            }))
    }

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
        let label = switch.map_or(Pixels::ZERO, |switch| text_width(switch.label, window));
        let room = self
            .width
            .get()
            .map_or(Room::Full, |width| Room::of(width, driver, label, rem));
        // They act on a tab.
        let steps_act = tab.is_some() && connected;
        let nav = |id: &'static str, icon: Lucide, label: &'static str, to: BrowserDestination| {
            Button::new(id)
                .ghost()
                .with_size(TOOL)
                .icon(icon)
                .disabled(!steps_act)
                .accessibility_label(label)
                .tooltip(label)
                .tooltip_placement(Placement::Bottom)
                .on_click(cx.listener(move |this, _, _, cx| this.navigate(to.clone(), cx)))
        };
        let [back, forward] = STEPS.map(|(id, icon, label, to)| nav(id, icon, label, to));
        let reload = nav(
            "browser-reload",
            Lucide::RotateCw,
            "Reload",
            BrowserDestination::Reload,
        );
        // A person types an address while they drive, to start a browser
        // that isn't running, which takes it over, and while that starts.
        let browser = self.browser(cx);
        let typed = driving || takes_address(browser.as_ref()) || self.driving.opening.is_some();
        let address = if typed {
            let url = tab
                .map(|tab| tab.url.clone())
                .or_else(|| self.driving.opening.clone())
                .or_else(|| self.driving.typed_for_new_tab());
            self.url_field(url.as_deref(), ground, line, window, cx)
        } else {
            let url = tab.map_or_default(|tab| tab.url.as_str());
            address(url, line, cx)
                .border_color(gpui_kit::transparent_black())
                .into_any_element()
        };
        let address = div()
            .flex_1()
            .min_w_0()
            .when(driving, |address| address.ml(space::PART))
            .when(switch.is_some(), |address| address.mr(space::PART))
            .child(address);
        let switch =
            switch.map(|switch| Self::driver_switch(switch, room, cx).disabled(!connected));
        // Nothing in it acts on a browser that isn't there.
        let runs = browser.is_some_and(|browser| {
            matches!(
                browser.state,
                BrowserState::Running | BrowserState::Starting
            )
        });
        let menu = runs.then(|| {
            let items = MenuItems {
                connected,
                steps: (driving && room == Room::Narrow).then_some(steps_act),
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
            .gap(space::PART)
            .px(space::SIBLING)
            .py(space::PART)
            .border_b_1()
            .border_color(cx.theme().border)
            .bg(ground)
            .child(measure)
            .when(driving, |bar| {
                bar.when(room != Room::Narrow, |bar| bar.child(back).child(forward))
                    .child(reload)
            })
            .child(address)
            .children(switch)
            .children(menu)
            .into_any_element()
    }

    /// The address as a field the person types a URL into, Enter loading
    /// it. Until it is focused, it reads as the agent's does, over the
    /// field: Kit's cuts a long text mid-letter, in one color. Focusing it
    /// selects the whole URL.
    fn url_field(
        &mut self,
        url: Option<&str>,
        ground: Hsla,
        line: IconLine,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> AnyElement {
        let field = self.url_input(window, cx);
        let typing = field.focus_handle(cx).is_focused(window);
        // A new tab's address is empty, ready to type in.
        let url = url.filter(|url| *url != BLANK).unwrap_or_default();
        if !typing && field.read(cx).value() != url {
            field.update(cx, |field, cx| field.set_value(url.to_owned(), window, cx));
        }
        // Here, not on the field's Focus event, which comes again as the
        // window gets the focus back, amid an edit.
        if typing && !self.url_typing {
            field.update(cx, |field, cx| field.select_all(window, cx));
        }
        self.url_typing = typing;
        let theme = cx.theme();
        let at_rest = (!typing && !url.is_empty()).then(|| {
            address(url, line, cx)
                .absolute()
                .inset_0()
                .border_color(theme.input)
                .bg(ground.blend(theme.input_background()))
                .cursor_text()
                .occlude()
                .on_click(cx.listener(|this, _, window, cx| {
                    let field = this.url_input(window, cx);
                    window.focus(&field.focus_handle(cx), cx);
                }))
        });
        div()
            .relative()
            .child(
                Input::new(&field)
                    .id("browser-url-field")
                    .aria_label("Address")
                    .with_size(TOOL)
                    .text_xs(),
            )
            .children(at_rest)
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
        let field = cx.new(|cx| InputState::new(window, cx).placeholder("Enter address"));
        let typed = cx.subscribe_in(
            &field,
            window,
            |this, field, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { .. } => {
                    let url = field.read(cx).value().to_string();
                    if !url.trim().is_empty() {
                        this.enter_url(url, cx);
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

    /// `switch`, its icon alone in a toolbar short of [`Room::Full`]. Hand
    /// back is the toolbar's one color, the ring's: the person has the page.
    fn driver_switch(switch: Switch, room: Room, cx: &Context<'_, Self>) -> Button {
        let button = Button::new(switch.id)
            .xsmall()
            .h_6()
            .min_w_6()
            .flex_none()
            .map(|button| {
                if room == Room::Full {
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

/// What a tab is called: its title, else its address.
pub(super) fn title(tab: &BrowserTab) -> &str {
    if tab.title.is_empty() {
        &tab.url
    } else {
        &tab.title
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

/// + at the end of the tabs, which opens one.
fn new_tab_button(cx: &Context<'_, BrowserSurface>) -> Button {
    Button::new("browser-new-tab")
        .ghost()
        .with_size(TOOL)
        .icon(Lucide::Plus)
        .accessibility_label("New tab")
        .tooltip("New tab")
        // Below, it would cover Hand back.
        .tooltip_placement(Placement::Left)
        .on_click(cx.listener(|this, _, window, cx| this.open_tab(window, cx)))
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

/// The address `url`, its host standing out, in a box the size and inset of
/// the field's, so the two read the same: an ellipsis ends one too long,
/// and its tooltip has the whole.
fn address(
    url: &str,
    line: IconLine,
    cx: &App,
) -> impl gpui_kit::StatefulInteractiveElement + gpui_kit::Styled + IntoElement + use<> {
    let theme = cx.theme();
    let (text, host) = read_as(url);
    let text = SharedString::from(text.to_owned());
    let named = if text.is_empty() {
        SharedString::from("Address")
    } else {
        SharedString::from(format!("Address: {text}"))
    };
    let url = SharedString::from(url.to_owned());
    let bright = HighlightStyle {
        color: Some(theme.foreground),
        ..HighlightStyle::default()
    };
    h_flex()
        .id("browser-url")
        .test_support()
        .role(Role::Label)
        .aria_label(named)
        .input_h(TOOL)
        .input_px(TOOL)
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
    /// Back and forward, which the toolbar has no room for.
    steps: Option<bool>,
    new_tab: Option<bool>,
}

/// The overflow menu: `items`, then Close browser, whoever drives.
fn more_menu(items: MenuItems, cx: &Context<'_, BrowserSurface>) -> impl IntoElement {
    let surface = cx.entity().downgrade();
    Button::new("browser-more")
        .ghost()
        .with_size(TOOL)
        .icon(Lucide::EllipsisVertical)
        .disabled(!items.connected)
        .accessibility_label("More")
        .tooltip("More")
        .tooltip_placement(Placement::Bottom)
        .dropdown_menu(move |menu, _, _| {
            let menu = match items.steps {
                Some(act) => STEPS.into_iter().fold(menu, |menu, (_, icon, label, to)| {
                    let surface = surface.clone();
                    menu.item(
                        PopupMenuItem::new(label)
                            .icon(Icon::new(icon))
                            .disabled(!act)
                            .on_click(move |_, _, cx| {
                                let to = to.clone();
                                let _ = surface.update(cx, |this, cx| this.navigate(to, cx));
                            }),
                    )
                }),
                None => menu,
            };
            let menu = match items.new_tab {
                Some(act) => {
                    let surface = surface.clone();
                    menu.item(
                        PopupMenuItem::new("New tab")
                            .icon(Icon::new(Lucide::Plus))
                            .disabled(!act)
                            .on_click(move |_, window, cx| {
                                let _ = surface.update(cx, |this, cx| this.open_tab(window, cx));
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
                        let _ = surface.update(cx, BrowserSurface::close_browser);
                    }),
            )
        })
}
