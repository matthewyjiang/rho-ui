//! A channel's row on the Bot page: its name, which opens its session, and
//! who may do something there; unfolded, what each account may do and what
//! the bot may read, each with what changes it.

use std::rc::Rc;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    menu::PopupMenuItem,
    setting::{RenderOptions, SettingItem},
    tag::Tag,
    tooltip::Tooltip,
    v_flex, ActiveTheme as _, AxisExt as _, Disableable as _, Icon, Side, Sizable as _,
    StyledExt as _, WindowExt as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, rems, Anchor, AnyElement, App, Div, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Rems, SharedString, StatefulInteractiveElement as _, Styled, Window,
};
use rho_ui_core::{BotAccount, BotChannel, BotChannelChange, BotFolder, BotLevel, Kind};

use super::{super::controls::more_button, head, pick, BotFields, Choice, OpenBot, View};
use crate::{
    bot::Bots,
    confirm::{Confirmation, Stakes},
    design::{space, LIST_ROW, TOOL},
    machines::MachineId,
    menus::DropdownMenu as _,
    projects::Projects,
    repo::folder_name,
    sidebar::SidebarView,
    title_bar::whole_on_hover,
    workspaces::{tilde, Workspaces},
};

/// How wide the level's column is: "Can start work" and its caret.
const LEVEL_WIDTH: Rems = rems(9.);

/// How wide the names of the two parts are beside them.
const PART_WIDTH: Rems = rems(5.5);

/// The levels an account can be given, with what each lets it do.
const LEVELS: [(BotLevel, &str); 3] = [
    (BotLevel::None, "Ignored"),
    (BotLevel::Ask, "Gets answers"),
    (BotLevel::Work, "Answers, and work you approve"),
];

fn level_name(level: BotLevel) -> &'static str {
    match level {
        BotLevel::None => "No access",
        BotLevel::Ask => "Can ask",
        BotLevel::Work => "Can start work",
        // One a newer rho sends.
        _ => "Other",
    }
}

fn account_icon(account: &BotAccount) -> Lucide {
    if account.bot {
        Lucide::Bot
    } else {
        Lucide::User
    }
}

pub(super) struct ChannelRow {
    bots: Entity<Bots>,
    sidebar: Entity<SidebarView>,
    workspaces: Entity<Workspaces>,
    projects: Entity<Projects>,
    open: OpenBot,
    view: View,
    machine: MachineId,
    channel: BotChannel,
    /// `#agents`.
    name: SharedString,
    /// Who has a level there, or why the bot can't answer there.
    who: SharedString,
    can_answer: bool,
    unfolded: bool,
}

impl ChannelRow {
    pub(super) fn new(
        fields: &BotFields,
        machine: &MachineId,
        channel: &BotChannel,
        view: View,
    ) -> Self {
        let who = if channel.missing {
            // Discord doesn't tell the two apart.
            "Deleted, or the bot can't see it".to_owned()
        } else if let Some(permission) = &channel.lacks {
            format!("Needs {permission}")
        } else {
            let names = channel.accounts.iter().map(|account| {
                if account.owner {
                    "You"
                } else {
                    account.name.as_str()
                }
            });
            names.collect::<Vec<_>>().join(", ")
        };
        Self {
            bots: fields.bots.clone(),
            sidebar: fields.sidebar.clone(),
            workspaces: fields.workspaces.clone(),
            projects: fields.projects.clone(),
            open: Rc::clone(&fields.open),
            view,
            machine: machine.clone(),
            name: format!("#{}", channel.name).into(),
            who: who.into(),
            can_answer: !channel.missing && channel.lacks.is_none(),
            unfolded: (fields.unfolded).contains(&(machine.clone(), channel.id.clone())),
            channel: channel.clone(),
        }
    }

    fn id(&self, part: &str) -> SharedString {
        format!("bot-channel-{part}-{}", self.channel.id).into()
    }

    pub(super) fn item(self) -> SettingItem {
        let keywords = [
            self.name.clone(),
            self.channel.server.name.clone().into(),
            self.who.clone(),
        ];
        SettingItem::render(move |options, _, cx| self.render(options, cx)).keywords(keywords)
    }

    fn render(&self, options: &RenderOptions, cx: &App) -> AnyElement {
        let narrow = options.layout().is_vertical();
        let parts = self.unfolded.then(|| {
            v_flex()
                .w_full()
                .gap_4()
                // Under the names.
                .when(!narrow, Styled::pl_7)
                .child(part("Access", self.access(cx), options, cx))
                .child(part("Folders", self.can_read(cx), options, cx))
        });
        ruled(cx)
            .id(self.id("row"))
            .test_support()
            .aria_label(self.who.clone())
            .gap(space::GROUP)
            .text_sm()
            .child(head(self.chevron(), self.heading(cx), self.menu()))
            .children(parts)
            .into_any_element()
    }

    fn chevron(&self) -> Button {
        let (view, machine, id) = (
            self.view.clone(),
            self.machine.clone(),
            self.channel.id.clone(),
        );
        let (icon, does) = if self.unfolded {
            (Lucide::ChevronDown, "Hide")
        } else {
            (Lucide::ChevronRight, "Show")
        };
        Button::new(self.id("fold"))
            .ghost()
            .with_size(TOOL)
            .icon(icon)
            .accessibility_label(format!("{does} who can use {}", self.name))
            .on_click(move |_, _, cx| {
                let _ = view.update(cx, |view, cx| view.toggle_channel(&machine, &id, cx));
            })
    }

    /// Its name and server over who may do something there, which open its
    /// session.
    fn heading(&self, cx: &App) -> Button {
        let theme = cx.theme();
        let (open, machine) = (Rc::clone(&self.open), self.machine.clone());
        let id = self.channel.id.clone();
        let who = if self.can_answer {
            theme.muted_foreground
        } else {
            theme.warning
        };
        Button::new(self.id("open"))
            .text()
            .flex_1()
            .min_w_0()
            .accessibility_label(format!("Open the session of {}", self.name))
            .child(
                // A button would set these tighter than text elsewhere.
                v_flex()
                    .w_full()
                    .min_w_0()
                    .items_start()
                    .line_height(rems(1.25))
                    .child(
                        h_flex()
                            .h_6()
                            .max_w_full()
                            .gap(space::SIBLING)
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .font_medium()
                                    .text_color(theme.foreground)
                                    .child(self.name.clone()),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_color(theme.muted_foreground)
                                    .child(SharedString::from(self.channel.server.name.clone())),
                            ),
                    )
                    // Its people are listed right below while it is open.
                    .when(!self.unfolded || !self.can_answer, |body| {
                        body.child(
                            div()
                                .max_w_full()
                                .truncate()
                                .text_color(who)
                                .child(self.who.clone()),
                        )
                    }),
            )
            .on_click(move |_, window, cx| {
                window.close_dialog(cx);
                open(&machine, Some(&id), window, cx);
            })
    }

    /// Asks for `change`, and tells `failed` if the answer is no.
    fn changes(
        &self,
        change: BotChannelChange,
        failed: String,
    ) -> impl Fn(&mut Window, &mut App) + Clone + 'static {
        let (bots, machine, id) = (
            self.bots.clone(),
            self.machine.clone(),
            self.channel.id.clone(),
        );
        move |window, cx| {
            bots.update(cx, |bots, cx| {
                bots.change(&machine, &id, change.clone(), failed.clone(), window, cx);
            });
        }
    }

    fn menu(&self) -> impl IntoElement {
        let name = self.name.clone();
        let remove = self.changes(BotChannelChange::Remove, format!("Couldn't remove {name}"));
        more_button(self.id("menu"), &self.name)
            .with_size(TOOL)
            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                let (name, remove) = (name.clone(), remove.clone());
                menu.item(
                    PopupMenuItem::new("Remove…").on_click(move |_, window, cx| {
                        let remove = remove.clone();
                        Confirmation {
                            icon: Lucide::Trash,
                            stakes: Stakes::Loss,
                            title: format!("Remove {name}?").into(),
                            consequence: "Who has access there is forgotten.".into(),
                            confirm: "Remove".into(),
                        }
                        .ask(window, cx, move |window, cx| remove(window, cx));
                    }),
                )
            })
    }

    fn access(&self, cx: &App) -> Div {
        let accounts = &self.channel.accounts;
        let rows = accounts.iter().map(|account| {
            let tag = match account {
                account if account.owner => Some("You"),
                account if account.bot => Some("Bot"),
                _ => None,
            };
            let same = accounts.iter().filter(|other| other.name == account.name);
            // Only their ids tell two of one name apart.
            let ids: Vec<_> = same.map(|other| other.id.as_str()).collect();
            let id = (ids.len() > 1).then_some(account.id.as_str());
            Line {
                id: format!("bot-account-{}-{}", self.channel.id, account.id),
                icon: account_icon(account),
                name: account.name.clone(),
                told_by: id.map(|id| (ending(id, &ids), id.to_owned())),
                tag,
            }
            .render(self.level(account, id, cx), cx)
        });
        let (bots, machine, id) = (
            self.bots.clone(),
            self.machine.clone(),
            self.channel.id.clone(),
        );
        v_flex()
            .items_start()
            .gap(space::SIBLING)
            .child(table(rows, cx))
            .child(
                add_button(self.id("add-account"))
                    .accessibility_label(format!("Add someone to {}", self.name))
                    .on_click(move |_, window, cx| add_account(&bots, &machine, &id, window, cx)),
            )
    }

    /// What `account` may do: the level asked for until its answer comes,
    /// then the one it has. The owner's is fixed. `id` is said where another
    /// has its name.
    fn level(&self, account: &BotAccount, id: Option<&str>, cx: &App) -> AnyElement {
        let state = self.bots.read(cx);
        let asked = state.asked_level(&self.machine, &self.channel.id, &account.id);
        let level = asked.unwrap_or(account.level);
        let column = div().w(LEVEL_WIDTH).flex_shrink_0();
        if account.owner {
            // In the frame of a button, unseen, for its text to line up.
            return column
                .px_2()
                .border_1()
                .border_color(gpui_kit::transparent_black())
                .child(level_name(level))
                .into_any_element();
        }
        let called = match id {
            Some(id) => format!("{} ({id})", account.name),
            None => account.name.clone(),
        };
        let failed = format!("Couldn't change what {called} can do");
        let set: Vec<_> = LEVELS
            .into_iter()
            .map(|(level, means)| {
                let account = account.id.clone();
                let change = BotChannelChange::Level { account, level };
                (
                    level_name(level),
                    means,
                    self.changes(change, failed.clone()),
                )
            })
            .collect();
        let button = Button::new(SharedString::from(format!(
            "bot-level-{}-{}",
            self.channel.id, account.id
        )))
        .outline()
        .with_size(TOOL)
        .w_full()
        .justify_between()
        .child(level_name(level))
        .accessibility_label(format!("{called}: {}", level_name(level)))
        .dropdown_caret(true)
        .disabled(asked.is_some())
        .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
            set.iter()
                .fold(menu.check_side(Side::Right), |menu, (name, means, set)| {
                    let set = set.clone();
                    let (name, means) = (*name, *means);
                    menu.item(
                        PopupMenuItem::element(move |_, cx| {
                            let muted = cx.theme().muted_foreground;
                            let means = div().text_xs().text_color(muted).child(means);
                            v_flex().flex_grow_1().py_1().child(name).child(means)
                        })
                        .accessibility_label(format!("{name}: {means}"))
                        .checked(name == level_name(level))
                        .on_click(move |_, window, cx| set(window, cx)),
                    )
                })
        });
        column.child(button).into_any_element()
    }

    fn can_read(&self, cx: &App) -> Div {
        let home = self.workspaces.read(cx).home(&self.machine);
        let rows = self.channel.can_read.iter().map(|folder| {
            let (icon, tag) = folder_mark(folder);
            let name =
                (folder.lead.clone()).unwrap_or_else(|| tilde(&folder.path, home.as_deref()));
            let control = self.disallow(folder, &name);
            Line {
                id: format!("bot-folder-{}", folder.path.display()),
                icon,
                name,
                told_by: None,
                tag,
            }
            .render(control, cx)
        });
        let (bots, sidebar, projects) = (
            self.bots.clone(),
            self.sidebar.clone(),
            self.projects.clone(),
        );
        let (machine, channel) = (self.machine.clone(), self.channel.clone());
        let none = channel.can_read.is_empty();
        v_flex()
            .items_start()
            .gap(space::SIBLING)
            .children((!none).then(|| table(rows, cx)))
            // With no row to name, the part's name is on the button's line.
            .child(
                h_flex().when(none, |line| line.h(LIST_ROW)).child(
                    add_button(self.id("add-folder"))
                        .accessibility_label(format!("Add a folder for {}", self.name))
                        .on_click(move |_, window, cx| {
                            let leads = sidebar.read(cx).rows();
                            let leads = leads.filter(|row| row.kind == Kind::Lead);
                            let leads = leads.filter(|row| row.id.machine == machine).map(|row| {
                                let name = row.display_title().to_string();
                                let lead = BotFolder::new(row.cwd.clone(), Some(name.clone()));
                                offered(&channel, lead, name, None)
                            });
                            let roots = projects.read(cx).roots();
                            let roots = roots.filter(|root| root.machine == machine).map(|root| {
                                let path = tilde(&root.path, home.as_deref());
                                let name = folder_name(&root.path);
                                let project = BotFolder::new(root.path.clone(), None);
                                offered(&channel, project, name, Some(path))
                            });
                            let choices = leads.chain(roots).flatten().collect();
                            pick::open(
                                &bots,
                                &machine,
                                "Search projects and leads",
                                "No projects or leads to add",
                                window,
                                cx,
                                async move |_, _| Ok(choices),
                            );
                        }),
                ),
            )
    }

    fn disallow(&self, folder: &BotFolder, name: &str) -> Button {
        let change = BotChannelChange::CanRead {
            path: folder.path.clone(),
            allowed: false,
        };
        let remove = self.changes(change, format!("Couldn't remove {name}"));
        let path = folder.path.display();
        Button::new(SharedString::from(format!("bot-unread-{path}")))
            .ghost()
            .with_size(TOOL)
            .icon(Lucide::X)
            .accessibility_label(format!("Remove {name}"))
            .on_click(move |_, window, cx| remove(window, cx))
    }
}

/// What shows a lead's folder from another.
fn folder_mark(folder: &BotFolder) -> (Lucide, Option<&'static str>) {
    match folder.lead {
        Some(_) => (Lucide::Network, Some("Lead")),
        None => (Lucide::Folder, None),
    }
}

/// `folder` to pick as `name`, unless the bot can read it for `channel`
/// already.
fn offered(
    channel: &BotChannel,
    folder: BotFolder,
    name: String,
    detail: Option<String>,
) -> Option<Choice> {
    let new = channel.can_read.iter().all(|has| has.path != folder.path);
    let (icon, tag) = folder_mark(&folder);
    new.then(|| Choice {
        icon,
        label: name.into(),
        detail: detail.map(SharedString::from),
        tag,
        id: folder.path.display().to_string(),
        channel: channel.id.clone(),
        change: BotChannelChange::CanRead {
            path: folder.path,
            allowed: true,
        },
    })
}

/// Offers those who wrote in `channel` of late and have no level there, to
/// give them one: at first, to ask.
fn add_account(
    bots: &Entity<Bots>,
    machine: &MachineId,
    channel: &str,
    window: &mut Window,
    cx: &mut App,
) {
    let channel = channel.to_owned();
    pick::open(
        bots,
        machine,
        "Search people and bots",
        "Nobody else wrote here lately",
        window,
        cx,
        async move |daemon, _| {
            let accounts = daemon.bot_channel_writers(&channel).await?;
            let new = accounts
                .into_iter()
                .filter(|account| account.level == BotLevel::None);
            Ok(new
                .map(|account| Choice {
                    icon: account_icon(&account),
                    label: account.name.into(),
                    // Two may share a name, so their ids tell them apart.
                    detail: Some(account.id.clone().into()),
                    tag: account.bot.then_some("Bot"),
                    id: account.id.clone(),
                    channel: channel.clone(),
                    change: BotChannelChange::Level {
                        account: account.id,
                        level: BotLevel::Ask,
                    },
                })
                .collect())
        },
    );
}

/// The place of a row under the bot's, with a line above it.
pub(super) fn ruled(cx: &App) -> Div {
    v_flex()
        .w_full()
        // As far below its line as the group keeps it above.
        .pt_4()
        .border_t_1()
        .border_color(cx.theme().border)
}

/// `content`, named `name` on the line of its first row, or over it where
/// that is narrow.
fn part(name: &'static str, content: Div, options: &RenderOptions, cx: &App) -> Div {
    let name = h_flex()
        .flex_shrink_0()
        .text_color(cx.theme().muted_foreground)
        .child(name);
    if options.layout().is_vertical() {
        v_flex()
            .gap(space::PART)
            .child(name)
            .child(content.w_full())
    } else {
        h_flex()
            .items_start()
            .gap(space::GROUP)
            .child(name.w(PART_WIDTH).h(LIST_ROW))
            .child(content.flex_1().min_w_0())
    }
}

/// `rows` in a border, a line between each two, which is no part of a row's
/// height.
fn table(rows: impl Iterator<Item = AnyElement>, cx: &App) -> Div {
    let border = cx.theme().border;
    v_flex()
        .w_full()
        .border_1()
        .border_color(border)
        .rounded(cx.theme().radius)
        .children(rows.enumerate().flat_map(|(ix, row)| {
            let between = div().w_full().border_t_1().border_color(border);
            let between = (ix > 0).then(|| between.into_any_element());
            between.into_iter().chain([row])
        }))
}

/// The end of `id` that no other of `ids` has, of at least four letters.
fn ending(id: &str, ids: &[&str]) -> String {
    let mut ends = id.char_indices().rev().skip(3).map(|(at, _)| &id[at..]);
    let one = |end: &&str| ids.iter().filter(|id| id.ends_with(*end)).count() == 1;
    let end = ends.find(one).unwrap_or(id);
    if end == id {
        id.to_owned()
    } else {
        format!("…{end}")
    }
}

/// A row of a table, which names what it is. All are one line and as tall,
/// whatever they hold.
struct Line {
    id: String,
    icon: Lucide,
    name: String,
    /// What tells it from another of its name, short and whole.
    told_by: Option<(String, String)>,
    tag: Option<&'static str>,
}

impl Line {
    /// The row, with `control` at its end.
    fn render(self, control: impl IntoElement, cx: &App) -> AnyElement {
        let name = div().id(SharedString::from(format!("{}-name", self.id)));
        let told_by = self.told_by.map(|(short, whole)| {
            div()
                .id(SharedString::from(format!("{}-told-by", self.id)))
                .flex_shrink_0()
                .text_color(cx.theme().muted_foreground)
                .tooltip(move |window, cx| Tooltip::new(whole.clone()).build(window, cx))
                .child(short)
        });
        let tag = self.tag.map(|tag| Tag::secondary().small().child(tag));
        h_flex()
            .id(SharedString::from(self.id))
            .test_support()
            .w_full()
            .h(LIST_ROW)
            .pl(space::SIBLING)
            .pr(space::PART)
            .gap(space::SIBLING)
            .child(Icon::new(self.icon).small().flex_shrink_0())
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(space::SIBLING)
                    .child(whole_on_hover(name, self.name.into()))
                    .children(told_by)
                    .children(tag.map(Styled::flex_shrink_0)),
            )
            .child(control)
            .into_any_element()
    }
}

fn add_button(id: SharedString) -> Button {
    Button::new(id)
        .outline()
        .with_size(TOOL)
        .icon(Lucide::Plus)
        .label("Add…")
}
