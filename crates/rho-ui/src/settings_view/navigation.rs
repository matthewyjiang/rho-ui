//! Local section navigation. Kit turns every named group into a sidebar
//! branch. Keep the heading with its contents instead and use Kit's own
//! page selection and group scrolling for jumps.
use super::{
    narrow::{self, Front},
    page_header, space,
};
use crate::menus::DropdownMenu as _;
use gpui_kit::component::text::Text;
use gpui_kit::component::{
    button::Button,
    h_flex,
    menu::PopupMenuItem,
    setting::{SettingGroup, SettingItem, SettingPage, SettingsState},
    Icon, IconName, Sizable as _,
};
use gpui_kit::component::{button::ButtonVariants as _, setting::SelectIndex};
use gpui_kit::{
    prelude::FluentBuilder, App, Div, Entity, FontWeight, ParentElement as _, SharedString,
    Styled as _, Window,
};

pub(super) struct Section {
    title: Option<SharedString>,
    icon: Option<Icon>,
    items: Vec<SettingItem>,
    /// What the search finds it by in place of its page's title.
    subject: Option<&'static str>,
    /// Whether it stands in for what is still being read.
    is_reading: bool,
}

impl FluentBuilder for Section {}

impl Section {
    pub(super) fn new() -> Self {
        Self {
            title: None,
            icon: None,
            items: Vec::new(),
            subject: None,
            is_reading: false,
        }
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

    /// Has the search find it by `subject` alone, not by its page's whole
    /// title, which names another subject too.
    pub(super) fn about(mut self, subject: &'static str) -> Self {
        self.subject = Some(subject);
        self
    }

    /// Shows `icon` before the title.
    pub(super) fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }

    fn into_group(
        mut self,
        front: Front,
        page: &'static str,
        scope: &[&'static str],
        search: Option<&SharedString>,
    ) -> SettingGroup {
        // Kit leaves a page without a match for good, so what is being read
        // matches any search until it is there.
        let search = search.filter(|_| self.is_reading);
        // Scope lives outside Kit's search surface now. A search for a
        // target should still lead to the settings it controls.
        for item in &mut self.items {
            let (SettingItem::Item { keywords, .. } | SettingItem::Element { keywords, .. }) = item;
            keywords.extend(scope.iter().copied().map(SharedString::from));
            keywords.extend(search.cloned());
        }
        let title = self.title;
        let heading = title.map(|title| heading(title, self.icon, &self.items));
        front.group(
            self.subject.unwrap_or(page),
            heading.into_iter().chain(self.items),
        )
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
/// heading for a hit on any child title, plain-text description or alias.
fn heading(title: SharedString, icon: Option<Icon>, items: &[SettingItem]) -> SettingItem {
    let mut terms = Vec::new();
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
    SettingItem::render(move |_, _, _| {
        h_flex()
            .gap(space::SIBLING)
            .text_sm()
            .font_weight(FontWeight::SEMIBOLD)
            .children(icon.clone().map(|icon| icon.small().flex_shrink_0()))
            .child(title.clone())
    })
    .keywords(terms)
}

type Tools = Box<dyn Fn(&mut Window, &mut App) -> Div>;
type Action = Box<dyn Fn() -> Button>;

pub(super) struct Destination {
    name: &'static str,
    page: SettingPage,
    sections: Vec<Section>,
    tools: Option<Tools>,
    action: Option<Action>,
    scope: &'static [&'static str],
}

impl Destination {
    pub(super) fn new(name: &'static str, icon: impl Into<Icon>) -> Self {
        Self {
            name,
            page: SettingPage::new(name)
                .icon(icon)
                .header_style(&page_header()),
            sections: Vec::new(),
            tools: None,
            action: None,
            scope: &[],
        }
    }

    pub(super) fn tools(mut self, tools: impl Fn(&mut Window, &mut App) -> Div + 'static) -> Self {
        self.scope = &["machine"];
        self.tools = Some(Box::new(tools));
        self
    }

    /// Puts the button that `action` makes, the page's one main action, at
    /// the end of its title's line.
    pub(super) fn action(mut self, action: impl Fn() -> Button + 'static) -> Self {
        self.action = Some(Box::new(action));
        self
    }

    pub(super) fn with_project(mut self) -> Self {
        self.scope = &["machine", "project"];
        self
    }

    pub(super) fn group(self, section: Section) -> Self {
        self.groups([section])
    }

    pub(super) fn groups(mut self, sections: impl IntoIterator<Item = Section>) -> Self {
        self.sections.extend(sections);
        self
    }

    /// The page as Kit draws it. `search` is what is typed in the search,
    /// for the selected page alone, which stays selected while it is read.
    pub(super) fn finish(
        self,
        front: Front,
        panel: &Entity<SettingsState>,
        search: Option<&SharedString>,
    ) -> SettingPage {
        let mut page = front.page(self.page);
        let below = self.tools.is_some() && front == Front::Page;
        if below {
            page = page.header_style(&narrow::header_over_tools());
        }
        let mut links = Vec::new();
        for (index, section) in self.sections.into_iter().enumerate() {
            if let Some(title) = &section.title {
                links.push((index, title.clone()));
            }
            page = page.group(section.into_group(front, self.name, self.scope, search));
        }
        let panel = panel.clone();
        page.title_suffix(move |window, cx| {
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
            let mut row = h_flex()
                .min_w_0()
                .gap(space::SIBLING)
                .pl(space::SIBLING)
                .font_weight(FontWeight::NORMAL);
            if !links.is_empty() {
                let panel = panel.clone();
                let links = links.clone();
                row = row.child(
                    // Kit caches an open menu by ID. A live refresh can move
                    // a section even when its label is unchanged.
                    Button::new(("page-sections", gpui_kit::hash(&links)))
                        .ghost()
                        .small()
                        .icon(IconName::ChevronDown)
                        .tooltip("Jump to section")
                        .accessibility_label("Jump to section")
                        .dropdown_menu(move |menu, _, _| {
                            links
                                .iter()
                                .fold(menu.scrollable(true), |menu, (index, title)| {
                                    let panel = panel.clone();
                                    let group_ix = Some(*index);
                                    menu.item(PopupMenuItem::new(title.clone()).on_click(
                                        move |_, window, cx| {
                                            panel.update(cx, |state, cx| {
                                                state.set_query("", window, cx);
                                                let page_ix = state.selected_index().page_ix;
                                                state.set_selected_index(
                                                    SelectIndex { page_ix, group_ix },
                                                    cx,
                                                );
                                            });
                                        },
                                    ))
                                })
                        }),
                );
            }
            let beside = match &self.tools {
                Some(tools) if below => {
                    let tools = tools(window, cx).flex_1().flex_nowrap();
                    narrow::under_title(h_flex().child(tools).child(row), window, cx)
                }
                Some(tools) => row.child(tools(window, cx)),
                None => row,
            };
            match &self.action {
                Some(action) => narrow::title_line(self.name, beside, action(), front, window, cx),
                None => beside,
            }
        })
    }
}
