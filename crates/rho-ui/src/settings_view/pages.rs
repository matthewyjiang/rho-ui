//! Each leaf is a Kit setting page. The sidebar groups leaves, so a match or
//! deep link selects exactly the same content as a click on a tab.
use super::*;
use crate::{rho_settings::Loaded, shared_changes::Scope};
use gpui_kit::component::{
    button::ButtonVariants as _,
    input::Input,
    scroll::ScrollableElement as _,
    setting::{SelectIndex, SettingPage},
    sidebar::{SidebarItem as _, SidebarMenu, SidebarMenuItem},
    tab::{Tab as TabItem, TabBar},
    v_flex,
};
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Tab {
    General,
    Appearance,
    Machines,
    Providers,
    Defaults,
    Lists,
    Runtimes,
    Behavior,
    YourAgents,
    Skills,
    Prompts,
    Mcp,
    Hooks,
    Plugins,
    WebSearch,
    Extensions,
    Triggers,
    SourceControl,
    Worktrees,
    Bots,
    Advanced,
}

pub(super) struct Page {
    pub(super) title: &'static str,
    icon: Lucide,
    pub(super) tabs: &'static [(Tab, &'static str)],
}

const fn page(title: &'static str, icon: Lucide, tabs: &'static [(Tab, &'static str)]) -> Page {
    Page { title, icon, tabs }
}

use self::Tab::{
    Advanced, Appearance, Behavior, Bots, Defaults, Extensions, General, Hooks, Lists, Machines,
    Mcp, Plugins, Prompts, Providers, Runtimes, Skills, SourceControl, Triggers, WebSearch,
    Worktrees, YourAgents,
};
const APP: &[Page] = &[
    page("General", Lucide::Settings, &[(General, "General")]),
    page("Appearance", Lucide::Palette, &[(Appearance, "Appearance")]),
    page("Machines", Lucide::Server, &[(Machines, "Machines")]),
];
const MACHINE: &[Page] = &[
    page(
        "Models",
        Lucide::Brain,
        &[
            (Providers, "Providers"),
            (Defaults, "Defaults"),
            (Lists, "Shown models"),
        ],
    ),
    page(
        "Runtimes",
        Lucide::SquareTerminal,
        &[(Runtimes, "Runtimes")],
    ),
    page(
        "Agents",
        Lucide::Bot,
        &[
            (Behavior, "Behavior"),
            (YourAgents, "Your agents"),
            (Skills, "Skills"),
            (Prompts, "Prompts"),
        ],
    ),
    page(
        "Tools",
        Lucide::Plug,
        &[
            (Mcp, "MCP"),
            (Hooks, "Hooks"),
            (Plugins, "Plugins"),
            (WebSearch, "Web search"),
        ],
    ),
    page(
        "Extensions",
        Lucide::FileCode,
        &[(Extensions, "Extensions")],
    ),
    page("Triggers", Lucide::Zap, &[(Triggers, "Triggers")]),
    page(
        "Git",
        Lucide::GitBranch,
        &[(SourceControl, "Source control"), (Worktrees, "Worktrees")],
    ),
    page("Bots", Lucide::MessageSquare, &[(Bots, "Bots")]),
    page("Advanced", Lucide::Settings2, &[(Advanced, "Advanced")]),
];
fn tabs() -> impl Iterator<Item = Tab> {
    APP.iter()
        .chain(MACHINE)
        .flat_map(|page| page.tabs.iter().map(|(tab, _)| *tab))
}
impl Tab {
    pub(super) fn index(self) -> usize {
        tabs()
            .position(|tab| tab == self)
            .expect("every settings tab is listed")
    }
    pub(super) fn selected(panel: &Entity<SettingsState>, cx: &App) -> Self {
        tabs()
            .nth(panel.read(cx).selected_index().page_ix)
            .unwrap_or(General)
    }
    pub(super) fn by_machine(self) -> bool {
        !matches!(self, General | Appearance | Machines)
    }
    pub(super) fn schema(self) -> bool {
        matches!(
            self,
            Providers | Defaults | Behavior | WebSearch | SourceControl | Worktrees | Advanced
        )
    }
    pub(super) fn page(self) -> &'static Page {
        APP.iter()
            .chain(MACHINE)
            .find(|p| p.tabs.iter().any(|(tab, _)| *tab == self))
            .expect("listed tab")
    }
    pub(super) fn title(self) -> &'static str {
        self.page()
            .tabs
            .iter()
            .find(|(tab, _)| *tab == self)
            .expect("listed tab")
            .1
    }
    pub(super) fn file_editor(key: &str) -> Option<Self> {
        match key.split('.').next()? {
            "internal_agents" => Some(YourAgents),
            "providers" => Some(Providers),
            "mcp" => Some(Mcp),
            "forges" => Some(SourceControl),
            "prompt_templates" => Some(Prompts),
            _ => None,
        }
    }

    pub(super) fn guide_tab(key: &str) -> Self {
        match key {
            "model.aliases" | "model.favorite_models" => Lists,
            _ => Advanced,
        }
    }

    pub(super) fn aliases(self, query: &str) -> &'static [&'static str] {
        match self {
            Mcp | Hooks if query.contains('&') => &["MCP & hooks"],
            Lists => &["Providers"],
            YourAgents => &["internal_agents"],
            Prompts => &["prompt_templates"],
            SourceControl => &["forges"],
            _ => &[],
        }
    }
}

impl SettingsView {
    /// Opens Settings on `tab`.
    pub(super) fn start_on(&mut self, tab: Tab, cx: &mut Context<'_, Self>) {
        self.detail = None;
        self.show_page();
        // Kit's reveal_item would tint the whole page.
        let page = SelectIndex {
            page_ix: tab.index(),
            group_ix: None,
        };
        self.panel
            .update(cx, |panel, cx| panel.set_selected_index(page, cx));
    }

    pub(super) fn choose(&mut self, tab: Tab, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.panel
            .update(cx, |panel, cx| panel.set_query("", window, cx));
        self.start_on(tab, cx);
        self.focus_no_field(window, cx);
        cx.notify();
    }

    fn menu(
        &self,
        pages: &'static [Page],
        matches: &[Tab],
        padding: gpui_kit::Rems,
        cx: &Context<'_, Self>,
    ) -> SidebarMenu {
        let selected = Tab::selected(&self.panel, cx);
        let searching = !self.panel.read(cx).query(cx).is_empty();
        let mut menu = SidebarMenu::new().gap_0();
        for page in pages {
            for &(tab, label) in page.tabs {
                if !matches.contains(&tab) {
                    continue;
                }
                let active = if searching {
                    tab == selected
                } else {
                    selected.page().title == page.title
                };
                let title = if searching && page.tabs.len() > 1 {
                    label
                } else {
                    page.title
                };
                let view = cx.weak_entity();
                menu = menu.child(
                    SidebarMenuItem::new(title)
                        .icon(page.icon)
                        .label_style(StyleRefinement::default().font_weight(FontWeight::NORMAL))
                        .py(padding)
                        .active(active)
                        .on_click(move |_, window, cx| {
                            let _ = view.update(cx, |this, cx| {
                                this.start_on(tab, cx);
                                this.focus_no_field(window, cx);
                                cx.notify();
                            });
                        }),
                );
                if !searching {
                    break;
                }
            }
        }
        menu
    }

    fn sidebar(
        &self,
        front: Front,
        matches: &[Tab],
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Div {
        // At 150% the twelve rows, search and picker need 648 px (27 rem)
        // with normal padding. Keep the larger touch targets on the phone.
        let padding =
            if front == Front::Both && dialog_size(window, cx).height < window.rem_size() * 27. {
                space::PART / 2.
            } else {
                space::PART
            };
        let app = self
            .menu(APP, matches, padding, cx)
            .render("settings-app", window, cx)
            .into_any_element();
        let machine = self
            .menu(MACHINE, matches, padding, cx)
            .render("settings-machine", window, cx)
            .into_any_element();
        let picker = self.rho_picker(&self.rho_scope(cx), cx);
        let search = div()
            .when(front == Front::List, |this| this.pr(rems(CLOSE_ROOM_REMS)))
            .on_action(cx.listener(|this, _: &Escape, window, cx| {
                if this.search.read(cx).value().is_empty() {
                    cx.propagate();
                } else {
                    this.panel
                        .update(cx, |state, cx| state.set_query("", window, cx));
                }
            }))
            .child(
                Input::new(&self.search)
                    .id("settings-search")
                    .prefix(IconName::Search)
                    .cleanable(true),
            );
        v_flex()
            .flex_shrink_0()
            .h_full()
            .p_2()
            .gap_2()
            .bg(cx.theme().tokens.sidebar)
            .rounded_l(cx.theme().radius_lg)
            .when(front == Front::List, |this| {
                this.w_full().rounded(cx.theme().radius_lg)
            })
            .when(front == Front::Both, |this| this.w(rems(PAGES_REMS)))
            .child(search)
            .child(
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scrollbar()
                    .child(app)
                    .child(
                        h_flex()
                            .flex_wrap()
                            .px_2()
                            .mt_3()
                            .mb_1()
                            .gap_1()
                            .min_w_0()
                            .justify_between()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(div().flex_shrink_0().child("On this machine"))
                            .child(picker(window, cx)),
                    )
                    .child(machine),
            )
    }

    pub(super) fn tabs(tab: Tab, front: Front, view: gpui_kit::WeakEntity<Self>) -> Div {
        let page = tab.page();
        let row = div().min_w_0().font_weight(FontWeight::NORMAL);
        if page.tabs.len() == 1 {
            return div();
        }
        if front == Front::Page {
            return row.child(
                Button::new("settings-tabs")
                    .ghost()
                    .label(tab.title())
                    .icon(Lucide::ChevronDown)
                    .dropdown_menu(move |menu, _, _| {
                        page.tabs.iter().fold(menu, |menu, &(to, title)| {
                            let view = view.clone();
                            menu.item(crate::menus::choice(title).checked(to == tab).on_click(
                                move |_, window, cx| {
                                    let _ = view.update(cx, |this, cx| this.choose(to, window, cx));
                                },
                            ))
                        })
                    }),
            );
        }
        row.w_full().child(
            TabBar::new("settings-tabs")
                .underline()
                .selected_index(
                    page.tabs
                        .iter()
                        .position(|(t, _)| *t == tab)
                        .expect("listed tab"),
                )
                .children(
                    page.tabs
                        .iter()
                        .map(|(_, title)| TabItem::new().label(*title).aria_label(*title)),
                )
                .on_click(move |index, window, cx| {
                    let _ =
                        view.update(cx, |this, cx| this.choose(page.tabs[*index].0, window, cx));
                }),
        )
    }

    fn general(&self, front: Front, cx: &mut Context<'_, Self>) -> Destination {
        let about = about::about_page(&self.machine_list, &self.installs, &self.updates, cx);
        Destination::new()
            .group(Section::named("Conversation").about("Appearance").items([
                send_key_item(),
                streaming_item(cx),
                scrolling_item(),
                turn_ticks_item(),
            ]))
            .group(notifications(cx))
            .group(self.panels_section(cx))
            .group(experimental::section(self.sync_items(front, cx)))
            .groups(about.sections)
    }

    /// File-only records have no category. Tables with an editor already
    /// appear on that editor's tab; the rest link to Rho's guide.
    fn setting_guides(&self, scope: &Scope, cx: &App) -> HashMap<Tab, Vec<SettingItem>> {
        let mut guides = HashMap::<Tab, Vec<SettingItem>>::new();
        let Scope::One(machine) = scope else {
            return guides;
        };
        let Some(Loaded::Ready(settings)) = self.rho_settings(cx).loaded(machine) else {
            return guides;
        };
        for (key, label, path) in settings.file_only() {
            if Tab::file_editor(key).is_some() {
                continue;
            }
            let tab = Tab::guide_tab(key);
            let Some(path) = path.strip_prefix('/') else {
                continue;
            };
            let url = format!("https://matthewyjiang.github.io/rho/{path}");
            let id = SharedString::from(format!("setting-guide-{key}"));
            let guide = SettingField::<SharedString>::render(move |_, _, _| {
                let url = url.clone();
                Button::new(id.clone())
                    .link()
                    .label("Guide")
                    .on_click(move |_, _, cx| cx.open_url(&url))
            });
            guides.entry(tab).or_default().push(
                SettingItem::new(label.to_owned(), guide)
                    .keywords([key.to_owned(), "Rho".to_owned()]),
            );
        }
        guides
    }

    fn destination(
        &mut self,
        tab: Tab,
        front: Front,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Destination {
        match tab {
            General => self.general(front, cx),
            Appearance => self.appearance_page(cx),
            Machines => unreachable!("custom inspector"),
            Providers => self
                .providers_page(window, cx)
                .group(Self::runtimes_link(cx)),
            Runtimes => self.runtimes_page(cx),
            Lists => {
                let machine = self.machine(cx);
                let section = unreachable_section(self.machine_list.read(cx), &machine)
                    .unwrap_or_else(|| self.models_group(&machine, &cx.weak_entity()));
                Destination::new().group(section)
            }
            YourAgents => self.agents_page(cx),
            Skills => self.skills_page(cx),
            Prompts => self.prompts_page(cx),
            Mcp | Hooks => self.configured_page(tab, cx),
            Plugins => self.plugins_page(cx),
            Extensions => self.extensions_page(cx),
            Triggers => self.triggers_page(cx),
            SourceControl => self.source_control_page(cx),
            Worktrees => self.worktrees_page(cx),
            Bots => self.bot_page(cx),
            Defaults | Behavior | WebSearch | Advanced => Destination::new(),
        }
    }
    fn pages(
        &mut self,
        front: Front,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> (Vec<SettingPage>, Vec<Tab>) {
        self.sync_providers(cx);
        let mut schema = self.rho_groups(window, cx);
        let scope = self.rho_scope(cx);
        let mut guides = self.setting_guides(&scope, cx);
        let selected = Tab::selected(&self.panel, cx);
        let query = self.panel.read(cx).query(cx);
        let lower = query.to_lowercase();
        let show_extensions = scope != Scope::All && self.has_extensions(cx);
        if !query.is_empty()
            || scope == Scope::All
            || self
                .detail
                .as_ref()
                .is_some_and(|detail| detail.tab() != selected)
            || (selected == Extensions && !show_extensions)
        {
            self.detail = None;
        }
        let mut matches = Vec::new();
        let mut content = Vec::new();
        for tab in tabs() {
            if tab == Machines {
                if "machines".contains(&lower)
                    || machines::KEYWORDS
                        .iter()
                        .any(|word| word.to_lowercase().contains(&lower))
                {
                    matches.push(tab);
                }
                content.push(front.page(Self::machines_page(front, cx)));
                continue;
            }
            if tab == General {
                if let Some(compare) = self.comparison(front, cx) {
                    content.push(compare);
                    matches.push(tab);
                    continue;
                }
            }
            let bound = !matches!(
                tab,
                General | Appearance | Defaults | Behavior | WebSearch | Advanced
            );
            let mut dest = if scope == Scope::All && bound {
                Destination::new()
                    .group(Section::new().item(nothing("Choose a machine to see these settings.")))
            } else {
                self.destination(tab, front, window, cx)
            };
            if let Some(groups) = schema.remove(&tab) {
                dest.sections.splice(0..0, groups);
            }
            if let Some(links) = guides.remove(&tab) {
                dest = dest.group(Section::new().items(links));
            }
            if dest.sections.is_empty() {
                dest = dest.group(Section::new().item(SettingItem::render(|_, _, _| {
                    div()
                        .id("settings-empty")
                        .test_support()
                        .text_sm()
                        .child("No settings available")
                })));
            }
            let (page, found) = dest.finish(
                tab,
                front,
                self,
                cx,
                &lower,
                (selected == tab).then_some(&query),
            );
            if found && (tab != Extensions || show_extensions) {
                matches.push(tab);
            }
            content.push(page);
        }
        (content, matches)
    }
}

impl Render for SettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let front = self.front(window);
        let (content, matches) = self.pages(front, window, cx);
        self.keep_hooks_revealed(cx);
        self.keep_box_in_view(window, cx);
        let sidebar = (front != Front::Page).then(|| self.sidebar(front, &matches, window, cx));
        let panel = gpui_kit::component::setting::Settings::new(if front == Front::List {
            "settings-list"
        } else {
            "settings-page"
        })
        .sidebar_width(Pixels::ZERO)
        .sidebar_size_range(Pixels::ZERO..Pixels::ZERO)
        .sidebar_style(&StyleRefinement::default().invisible())
        .searchable(false)
        .state(&self.panel)
        .with_group_variant(GroupBoxVariant::Normal)
        .pages(content);
        let view = h_flex()
            .id("settings-view")
            .test_support()
            .on_key_down(
                cx.listener(|this, event: &gpui_kit::KeyDownEvent, window, cx| {
                    let key = &event.keystroke;
                    if key.key == "f"
                        && main_modifier(key.modifiers, cx)
                        && !key.modifiers.alt
                        && !key.modifiers.shift
                    {
                        this.find(window, cx);
                        cx.stop_propagation();
                    }
                }),
            )
            .h(dialog_size(window, cx).height)
            .min_h_0()
            .children(sidebar)
            .child(
                v_flex()
                    .h_full()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .when(front == Front::List, gpui_kit::Styled::invisible)
                    .child(div().min_h_0().flex_1().child(panel)),
            );
        self.narrowed(view, front, cx)
    }
}
