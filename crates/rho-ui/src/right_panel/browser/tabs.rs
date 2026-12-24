//! The row of the browser's tabs, once there are two. While the person
//! drives, it switches, closes and opens them; while the agent does, a tab
//! can be looked at, and the agent's own is marked.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    spinner::Spinner,
    tab::{Tab, TabBar},
    Disableable as _, Icon, Placement, Sizable as _, Size,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, AnyElement, App, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    Pixels, Rems, SharedString, StatefulInteractiveElement as _, Styled as _, Window,
};
use rho_ui_core::{BrowserDriver, BrowserTab, BrowserTabAction, SessionBrowser};

use super::{
    chrome::{text_width, whole, Pointing},
    BrowserSurface,
};
use crate::design::space;

/// The widest a tab gets: 192 px.
const TAB_MOST: Rems = Rems(12.);

/// The mark before a tab's title with its gaps, 20 px.
const TAB_MARK: Rems = Rems(1.25);

/// How large the tabs are, by what the person points with.
#[derive(Clone, Copy)]
struct TabSize {
    bar: Size,
    /// The narrowest a tab gets before the tabs scroll, and the narrowest
    /// with room for a close button when it isn't selected.
    least: Rems,
    closes: Rems,
    /// What a tab has beside its title: its padding, with the 4 px that the
    /// text and rounding may take, and the close button after it with its
    /// gap.
    padding: Rems,
    close: Rems,
    /// The curves of the end tabs, and + with its margin.
    ends: Rems,
    add: Rems,
}

impl TabSize {
    /// 80 px at the least, five letters beside a mark, and 128 to close.
    const MOUSE: Self = Self {
        bar: Size::Small,
        least: Rems(5.),
        closes: Rems(8.),
        padding: Rems(1.25),
        close: Rems(1.75),
        ends: Rems(0.75),
        add: Rems(3.),
    };
    /// Close and + as large as the toolbar's, the same title beside them.
    const FINGER: Self = Self {
        bar: Size::Large,
        least: Rems(7.),
        closes: Rems(10.),
        padding: Rems(2.25),
        close: Rems(2.25),
        ends: Rems(1.),
        add: Rems(3.),
    };

    fn of(cx: &App) -> Self {
        match Pointing::of(cx) {
            Pointing::Mouse => Self::MOUSE,
            Pointing::Finger => Self::FINGER,
        }
    }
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
    fn needs(&self, closes: Closes, size: TabSize, window: &Window) -> Pixels {
        let part = |has: bool, width: Rems| if has { width } else { Rems::ZERO };
        let around = size.padding
            + part(self.mark.is_some(), TAB_MARK)
            + part(self.tab.is_some() && closes.shows(self), size.close);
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
        // Without a connection no other tab's page can come, and the last
        // frame would go.
        let connected = self.down(cx).is_none();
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
        let mut row: Vec<Entry<'_>> = listed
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
        let size = TabSize::of(cx);
        let (widest, closes) = self.fit(&row, browser.driver, size, window);
        let tabs = row.iter().enumerate().map(|(ix, entry)| {
            let close = entry
                .tab
                .filter(|_| closes.shows(entry))
                .map(|tab| Self::close_button(ix, tab, cx).disabled(!connected));
            entry
                .draw()
                .disabled(!connected)
                .when_some(close, Tab::suffix)
        });
        let ids: Vec<String> = listed.iter().map(|tab| tab.tab.clone()).collect();
        let bar = TabBar::new("browser-tabs")
            .folder()
            .with_size(size.bar)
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
                        .child(new_tab_button(cx).disabled(new_tab || !connected)),
                )
            });
        Some(
            div()
                .id("browser-tab-row")
                .test_support()
                .flex_shrink_0()
                .child(bar)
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
    fn fit(
        &self,
        row: &[Entry<'_>],
        driver: BrowserDriver,
        size: TabSize,
        window: &Window,
    ) -> (Pixels, Closes) {
        let rem = window.rem_size();
        let room = self.width.get().map_or(Pixels::MAX, |width| {
            let ends = if driver == BrowserDriver::User {
                size.ends + size.add
            } else {
                size.ends
            };
            let gaps = Rems(0.25) * f32::from(u16::try_from(row.len()).unwrap_or(u16::MAX));
            width - (ends + gaps).to_pixels(rem)
        });
        let widest = |closes: Closes| {
            let needs = row.iter().map(|entry| entry.needs(closes, size, window));
            share(room, needs.collect())
        };
        let (widest, closes) = if driver == BrowserDriver::User {
            let all = widest(Closes::All);
            if all >= size.closes.to_pixels(rem) {
                (all, Closes::All)
            } else {
                (widest(Closes::Selected), Closes::Selected)
            }
        } else {
            (widest(Closes::None), Closes::None)
        };
        let widest = widest.clamp(size.least.to_pixels(rem), TAB_MOST.to_pixels(rem));
        (widest, closes)
    }

    /// The button that closes `tab`, the row's `ix`th.
    fn close_button(ix: usize, tab: &BrowserTab, cx: &Context<'_, Self>) -> Button {
        let id = tab.tab.clone();
        Button::new(("browser-close-tab", ix))
            .ghost()
            .with_size(Pointing::of(cx).tool())
            .icon(Icon::new(Lucide::X).xsmall())
            .accessibility_label(format!("Close {}", title(tab)))
            .tooltip("Close tab")
            // Below, it would cover the toolbar.
            .tooltip_placement(Placement::Left)
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.tab(BrowserTabAction::Close { tab: id.clone() }, cx);
            }))
    }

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

/// + at the end of the tabs, which opens one.
fn new_tab_button(cx: &Context<'_, BrowserSurface>) -> Button {
    Button::new("browser-new-tab")
        .ghost()
        .with_size(Pointing::of(cx).tool())
        .icon(Lucide::Plus)
        .accessibility_label("New tab")
        .tooltip("New tab")
        // Below, it would cover Hand back.
        .tooltip_placement(Placement::Left)
        .on_click(cx.listener(|this, _, window, cx| this.open_tab(window, cx)))
}
