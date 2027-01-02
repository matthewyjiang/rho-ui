//! Local section navigation. Kit turns every named group into a sidebar
//! branch. Keep the heading with its contents instead and use Kit's own
//! page selection and group scrolling for jumps.
use super::{
    dialog_size,
    narrow::{self, Front},
    page_header, space, MIN_WIDTH_REMS,
};
use crate::{design::TOOL, menus::DropdownMenu as _};
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::text::Text;
use gpui_kit::component::{
    button::Button,
    h_flex,
    separator::Separator,
    setting::{RenderOptions, SettingGroup, SettingItem, SettingPage},
    v_flex, Icon, IconName, Sizable as _,
};
use gpui_kit::component::{button::ButtonVariants as _, setting::SelectIndex};
use gpui_kit::{
    div, prelude::FluentBuilder, AnyElement, App, Context, Div, FontWeight, IntoElement,
    ParentElement as _, Rems, SharedString, StyleRefinement, Styled, Window,
};

pub(super) struct Section {
    title: Option<SharedString>,
    /// A muted line right under the title.
    description: Option<SharedString>,
    icon: Option<Icon>,
    items: Vec<SettingItem>,
    /// Supporting rows below the last setting, without another divider.
    details: Vec<SettingItem>,
    /// Another name for the section, such as its former page.
    subject: Option<&'static str>,
    /// Whether it stands in for what is still being read.
    is_reading: bool,
    action: Option<Action>,
    /// What else the search finds its title by.
    keywords: &'static [&'static str],
    spacing: Spacing,
}

/// What is between the items of a section.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Spacing {
    /// A line, with room around it.
    Lines,
    /// Nothing: they are [`row`]s.
    Rows,
}

/// How tall a [`row`] is, at least: 40 px, which leaves 4 px above and below
/// a 32 px control.
pub(super) const ROW: Rems = Rems(2.5);
/// The gap Kit leaves between the items of a group, `gap_4`.
const ITEM_GAP: Rems = Rems(1.);

/// A row of [`Section::rows`], found by `keywords`: it touches the next one,
/// so what it draws brings its own height.
pub(super) fn row<E: IntoElement>(
    keywords: impl IntoIterator<Item = SharedString>,
    draw: impl Fn(&RenderOptions, &mut Window, &mut App) -> E + 'static,
) -> SettingItem {
    SettingItem::render(move |options, window, cx| {
        div().my(-(ITEM_GAP * 0.5)).child(draw(options, window, cx))
    })
    .keywords(keywords)
}

impl FluentBuilder for Section {}

impl Section {
    pub(super) fn new() -> Self {
        Self {
            title: None,
            description: None,
            icon: None,
            items: Vec::new(),
            details: Vec::new(),
            subject: None,
            is_reading: false,
            action: None,
            keywords: &[],
            spacing: Spacing::Lines,
        }
    }

    /// Lists `rows`, each made by [`row`], with nothing between them.
    pub(super) fn rows(mut self, rows: impl IntoIterator<Item = SettingItem>) -> Self {
        self.spacing = Spacing::Rows;
        self.items(rows)
    }

    /// Stands in for contents of the page that are still being read. A
    /// search can't tell yet whether they match, so it stays on the page.
    pub(super) fn reading(mut self) -> Self {
        self.is_reading = true;
        self
    }

    pub(super) fn named(title: impl Into<SharedString>) -> Self {
        Self {
            title: Some(title.into()),
            ..Self::new()
        }
    }

    pub(super) fn description(mut self, text: impl Into<SharedString>) -> Self {
        debug_assert!(self.title.is_some(), "the line goes under the title");
        self.description = Some(text.into());
        self
    }

    /// Include `subject` in searches for every item in this section.
    pub(super) fn about(mut self, subject: &'static str) -> Self {
        self.subject = Some(subject);
        self
    }

    /// Shows `icon` before the title.
    pub(super) fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }

    /// Puts what `action` makes, which adds to the section, at the end of its
    /// title's line. The search finds it by `keywords`.
    pub(super) fn action<E: IntoElement>(
        mut self,
        keywords: &'static [&'static str],
        action: impl Fn(&Window, &App) -> E + 'static,
    ) -> Self {
        debug_assert!(self.title.is_some(), "the action goes on the title's line");
        self.action = Some(Box::new(move |window, cx| {
            action(window, cx).into_any_element()
        }));
        self.keywords = keywords;
        self
    }

    /// Kit virtualizes the groups. Count only the space known before drawing:
    /// `page.rs` pads a group by one rem each way, `group_box.rs` spaces its
    /// children one rem apart, and each separator has a gap on both sides.
    fn minimum_height(&self) -> f32 {
        if self.items.is_empty() {
            return 0.;
        }
        let mut height = if self.title.is_some() { 4. } else { 2. };
        for (index, item) in self.items.iter().enumerate() {
            if index > 0 {
                height += 2.;
            }
            if let SettingItem::Item { description, .. } = item {
                height += crate::design::ROW_LINE.0;
                if description.is_some() {
                    height += crate::design::ROW_LINE.0;
                }
            }
        }
        height
    }

    fn into_group(
        mut self,
        front: Front,
        page: &'static str,
        query: &str,
        found: &mut bool,
        terms: &[&'static str],
        search: Option<&SharedString>,
    ) -> SettingGroup {
        // Kit leaves a page without a match for good, so what is being read
        // matches any search until it is there.
        let search = search.filter(|_| self.is_reading);
        // Scope lives outside Kit's search surface now. A search for a
        // target should still lead to the settings it controls.
        for item in self.items.iter_mut().chain(&mut self.details) {
            let (SettingItem::Item { keywords, .. } | SettingItem::Element { keywords, .. }) = item;
            keywords.extend(terms.iter().copied().map(SharedString::from));
            keywords.extend(search.cloned());
            keywords.extend(self.title.iter().cloned());
            keywords.extend(self.subject.map(SharedString::from));
            keywords.extend(self.keywords.iter().copied().map(SharedString::from));
            *found |= query.is_empty()
                || keywords
                    .iter()
                    .any(|word| word.to_lowercase().contains(query));
            if !*found {
                if let SettingItem::Item {
                    title, description, ..
                } = item
                {
                    *found = title.to_lowercase().contains(query)
                        || matches!(description,Some(Text::String(text)) if text.to_lowercase().contains(query));
                }
            }
        }
        let title = self.title;
        let heading = title.map(|title| {
            heading(
                title,
                self.description,
                self.icon,
                self.action,
                self.keywords,
                &self.items,
                self.spacing,
            )
        });
        let mut rows = Vec::new();
        rows.extend(heading);
        for (index, item) in self.items.into_iter().enumerate() {
            if index > 0 && query.is_empty() && self.spacing == Spacing::Lines {
                rows.push(SettingItem::render(|_, _, _| Separator::horizontal()));
            }
            rows.push(item);
        }
        front.group(page, rows.into_iter().chain(self.details))
    }

    pub(super) fn details(mut self, details: Vec<SettingItem>) -> Self {
        self.details = details;
        self
    }

    pub(super) fn item(self, item: SettingItem) -> Self {
        self.items([item])
    }

    pub(super) fn items(mut self, items: impl IntoIterator<Item = SettingItem>) -> Self {
        self.items.extend(items);
        self
    }
}

/// Kit filters items independently, including custom headings. Keep the
/// heading for a hit on any child title, plain-text description or alias, on
/// `title` itself, and on `keywords`, its action's.
fn heading(
    title: SharedString,
    description: Option<SharedString>,
    icon: Option<Icon>,
    action: Option<Action>,
    keywords: &[&'static str],
    items: &[SettingItem],
    spacing: Spacing,
) -> SettingItem {
    let mut terms = vec![title.clone()];
    terms.extend(description.clone());
    terms.extend(keywords.iter().copied().map(SharedString::from));
    for item in items {
        let keywords = match item {
            SettingItem::Item {
                title,
                description,
                keywords,
                ..
            } => {
                terms.push(title.clone());
                if let Some(Text::String(text)) = description {
                    terms.push(text.clone());
                }
                keywords
            }
            SettingItem::Element { keywords, .. } => keywords,
        };
        terms.extend_from_slice(keywords);
    }
    SettingItem::render(move |_, window, cx| {
        let line = h_flex()
            .w_full()
            .min_h_6()
            .gap(space::SIBLING)
            .font_weight(FontWeight::SEMIBOLD)
            .children(icon.clone().map(|icon| icon.small().flex_shrink_0()))
            .child(div().flex_1().min_w_0().child(title.clone()))
            .children(action.as_ref().map(|action| at_end(action, window, cx)));
        let under = description.clone();
        v_flex()
            .w_full()
            // Text needs the whole gap to the first row, a title less.
            .when(under.is_none(), Styled::mb_neg_1)
            // The row above ends below its item.
            .when(spacing == Spacing::Rows, Styled::mt_1)
            .text_sm()
            .child(line)
            .children(under.map(|text| super::Tone::Muted.text(text, cx)))
    })
    .keywords(terms)
}

fn clear_section(
    panel: &gpui_kit::Entity<super::SettingsState>,
    window: &mut Window,
    cx: &mut App,
) {
    // Once Kit has scrolled to the group, highlight its destination
    // again. There is no sidebar item for a local section.
    let selected = panel.read(cx).selected_index();
    if selected.group_ix.is_some() {
        let panel = panel.clone();
        window.defer(cx, move |_, cx| {
            panel.update(cx, |state, cx| {
                if state.selected_index() == selected {
                    state.set_selected_index(
                        SelectIndex {
                            group_ix: None,
                            ..selected
                        },
                        cx,
                    );
                }
            });
        });
    }
}

fn jump_menu(
    panel: gpui_kit::Entity<super::SettingsState>,
    links: Vec<(usize, SharedString)>,
) -> impl IntoElement {
    // Kit caches an open menu by ID. A live refresh can move
    // a section even when its label is unchanged.
    Button::new(("page-sections", gpui_kit::hash(&links)))
        .ghost()
        .small()
        .icon(IconName::ChevronDown)
        .label("Jump to section")
        .accessibility_label("Jump to section")
        .dropdown_menu(move |menu, _, _| {
            links
                .iter()
                .fold(menu.scrollable(true), |menu, (index, title)| {
                    let panel = panel.clone();
                    let group_ix = Some(*index);
                    menu.item(
                        crate::menus::choice(title.clone()).on_click(move |_, window, cx| {
                            panel.update(cx, |state, cx| {
                                state.set_query("", window, cx);
                                let page_ix = state.selected_index().page_ix;
                                state.set_selected_index(SelectIndex { page_ix, group_ix }, cx);
                            });
                        }),
                    )
                })
        })
}

type Tools = Box<dyn Fn(&mut Window, &mut App) -> Div>;
type Action = Box<dyn Fn(&Window, &App) -> AnyElement>;

/// What `action` makes, as it ends a title's line.
fn at_end(action: &Action, window: &Window, cx: &App) -> Div {
    let action = action(window, cx);
    div()
        .flex_shrink_0()
        .font_weight(FontWeight::NORMAL)
        .child(action)
}

/// The button with `label` that adds to a page or a section, for the line of
/// its title.
pub(super) fn add_button(
    id: &'static str,
    label: &'static str,
    window: &Window,
    cx: &App,
) -> Button {
    title_button(id, Lucide::Plus, label, window, cx)
}

/// A page's Refresh, beside its title.
pub(super) fn refresh_button(id: &'static str) -> Button {
    // Small, as Kit's own Reset in the page's header is.
    Button::new(id)
        .ghost()
        .small()
        .icon(Lucide::RotateCw)
        .accessibility_label("Refresh")
        .tooltip("Refresh")
}

/// A button for the line of a title: `icon` and `label`, or `icon` alone where
/// the window squeezes the dialog, whose titles leave no room for both.
pub(super) fn title_button(
    id: &'static str,
    icon: Lucide,
    label: &'static str,
    window: &Window,
    cx: &App,
) -> Button {
    let button = Button::new(id).outline().with_size(TOOL).icon(icon);
    if dialog_size(window, cx).width < window.rem_size() * MIN_WIDTH_REMS {
        button.accessibility_label(label).tooltip(label)
    } else {
        button.label(label)
    }
}

pub(super) struct Destination {
    pub(super) sections: Vec<Section>,
    tools: Option<Tools>,
    action: Option<Action>,
    /// What the search finds every row of the page by.
    terms: Vec<&'static str>,
}

impl Destination {
    pub(super) fn new() -> Self {
        Self {
            sections: Vec::new(),
            tools: None,
            action: None,
            terms: Vec::new(),
        }
    }

    pub(super) fn tools(mut self, tools: impl Fn(&mut Window, &mut App) -> Div + 'static) -> Self {
        self.terms.push("machine");
        self.tools = Some(Box::new(tools));
        self
    }

    /// Puts what `action` makes, the page's main action, at the end of its
    /// title's line. The search looks at no title of a page, so it finds the
    /// page's rows by `keywords`.
    pub(super) fn action<E: IntoElement>(
        mut self,
        keywords: &[&'static str],
        action: impl Fn(&Window, &App) -> E + 'static,
    ) -> Self {
        self.action = Some(Box::new(move |window, cx| {
            action(window, cx).into_any_element()
        }));
        self.terms.extend(keywords);
        self
    }

    pub(super) fn with_project(mut self) -> Self {
        self.terms.push("project");
        self
    }

    pub(super) fn group(self, section: Section) -> Self {
        self.groups([section])
    }

    pub(super) fn groups(mut self, sections: impl IntoIterator<Item = Section>) -> Self {
        self.sections.extend(sections);
        self
    }

    /// The style of the header Kit draws, with `over` under its title.
    fn header(
        &self,
        front: Front,
        over: Option<narrow::Header>,
        heading: &narrow::Heading,
    ) -> StyleRefinement {
        let is_detail = matches!(heading, narrow::Heading::Detail(_));
        let mut header = match over {
            Some(rows) => narrow::header_over_tools(front, rows),
            None if is_detail || front == Front::Page => {
                page_header().pl(gpui_kit::rems(narrow::BACK_ROOM_REMS))
            }
            None => page_header(),
        };
        let in_rows = |section: &Section| section.spacing == Spacing::Rows;
        if over.is_none() && self.sections.iter().any(in_rows) {
            header = header.pb(space::PART);
        }
        if is_detail {
            // Kit names the page in the list by its title too, and can't cut
            // it to fit: the line over it draws the detail's instead.
            header = header.text_color(gpui_kit::transparent_black());
        }
        header
    }

    /// The page as Kit draws it. `search` is what is typed in the search,
    /// for the selected page alone, which stays selected while it is read.
    pub(super) fn finish(
        mut self,
        tab: super::Tab,
        front: Front,
        view: &super::SettingsView,
        cx: &Context<'_, super::SettingsView>,
        query: &str,
        search: Option<&SharedString>,
    ) -> (SettingPage, bool) {
        let detail = view.detail.as_ref().filter(|detail| detail.tab() == tab);
        let title = tab.page().title;
        let name = detail.map_or_else(|| SharedString::from(title), super::Detail::title);
        let heading = narrow::Heading::of(detail);
        let mut page = front.page(SettingPage::new(title));
        let panel = &view.panel;
        let handle = cx.weak_entity();
        let scoped = front == Front::Page
            && tab.by_machine()
            && detail.is_none_or(super::Detail::by_machine);
        let picker = scoped.then(|| view.rho_picker(&view.rho_scope(cx), cx));
        let tabbed = tab.page().tabs.len() > 1;
        let below = self.tools.is_some() && front == Front::Page;
        let under = heading.subtitle().filter(|_| front == Front::Page).cloned();
        let over = (scoped || tabbed || under.is_some()).then_some(if below {
            narrow::Header::TabsAndTools
        } else {
            narrow::Header::Tabs
        });
        if front != Front::List {
            page = page.header_style(&self.header(front, over, &heading));
        }
        self.terms.extend([title, tab.title()]);
        self.terms.extend(tab.aliases(query));
        let mut found = false;
        let height: f32 = self.sections.iter().map(Section::minimum_height).sum();
        let browsing = query.is_empty();
        let mut links = Vec::new();
        for (index, section) in self.sections.into_iter().enumerate() {
            if let Some(title) = &section.title {
                links.push((index, title.clone()));
            }
            page = page.group(section.into_group(
                front,
                title,
                query,
                &mut found,
                &self.terms,
                search,
            ));
        }
        let panel = panel.clone();
        let page = page.title_suffix(move |window, cx| {
            clear_section(&panel, window, cx);
            let mut row = h_flex()
                .min_w_0()
                .gap(space::SIBLING)
                .pl(space::SIBLING)
                .font_weight(FontWeight::NORMAL);
            let screen = dialog_size(window, cx).height / window.rem_size();
            if browsing && links.len() > 1 && height > 2. * screen {
                row = row.child(jump_menu(panel.clone(), links.clone()));
            }
            let mut beside = row;
            if let Some(tools) = &self.tools {
                if !below {
                    beside = beside.child(tools(window, cx).flex_1().flex_nowrap());
                }
            }
            let mut action = self
                .action
                .as_ref()
                .map(|action| at_end(action, window, cx));
            let rows = if tabbed || scoped {
                let tabs = super::SettingsView::tabs(tab, front, handle.clone());
                let mut header_rows = v_flex().gap(space::SIBLING).child(
                    h_flex()
                        .min_w_0()
                        .justify_between()
                        .child(tabs)
                        .children(if tab == super::Tab::Worktrees && !below {
                            action.take()
                        } else {
                            None
                        })
                        .children(picker.as_ref().map(|picker| picker(window, cx))),
                );
                if let Some(tools) = self.tools.as_ref().filter(|_| below) {
                    header_rows = header_rows.child(
                        tools(window, cx).flex_nowrap().justify_between().children(
                            if tab == super::Tab::Worktrees {
                                action.take()
                            } else {
                                None
                            },
                        ),
                    );
                }
                Some(narrow::under_title(header_rows, front, window, cx))
            } else {
                under.clone().map(|text| {
                    let text = super::Tone::Muted.text(text, cx);
                    narrow::under_title(text, front, window, cx)
                })
            };
            narrow::title_line(name.clone(), &heading, beside, action, front, window, cx)
                .children(rows)
        });
        (page, found)
    }
}
