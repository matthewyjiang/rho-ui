//! The Bot page: the chosen machine's bot, which people @ in Discord (see
//! [`crate::bot`]), how it stands, and the channels it answers in, each
//! with what every account may do there and the folders the bot may read
//! for it. A click on a channel's name opens the session that answers
//! there. The daemon pushes every change, so there is nothing to refresh.

mod add;
mod channel;
mod pick;
mod token;

pub(crate) use add::rename as rename_bot;

use std::{collections::HashSet, rc::Rc};

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    menu::PopupMenuItem,
    setting::{RenderOptions, SettingField, SettingItem},
    v_flex, ActiveTheme as _, AxisExt as _, Sizable as _, StyledExt as _, WindowExt as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, rems, Anchor, AnyElement, App, Context, Div, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription,
    WeakEntity, Window,
};
use rho_ui_core::{Bot, BotChannelChange, BotConnection, BotDiscord};

use super::{
    controls::more_button, machine_picker, outdated_item, unreachable_section, value, Destination,
    Section, SettingsView, Tone,
};
use crate::{
    bot::{Bots, Listing},
    bot_face::face,
    confirm::{Confirmation, Stakes},
    design::{space, TOOL},
    machines::MachineId,
    menus::DropdownMenu as _,
    projects::Projects,
    pull_requests,
    sidebar::SidebarView,
    workspaces::Workspaces,
};
use channel::ChannelRow;
use pick::Choice;
use token::Token;

/// Opens the private chat of a machine's bot, or the session that answers in
/// a channel, by the channel's id.
pub(crate) type OpenBot = Rc<dyn Fn(&MachineId, Option<&str>, &mut Window, &mut App)>;

/// What the page reads.
pub(super) struct BotFields {
    bots: Entity<Bots>,
    /// The listed sessions: the leads whose folders the bot may read.
    sidebar: Entity<SidebarView>,
    /// The machines' home folders.
    workspaces: Entity<Workspaces>,
    projects: Entity<Projects>,
    open: OpenBot,
    /// The channels unfolded, by machine and id.
    unfolded: HashSet<(MachineId, String)>,
    /// Whether the page has been listed: it stays then, as the machine's
    /// connection comes and goes.
    listed: bool,
    _changes: Subscription,
}

impl BotFields {
    /// Lists the page whatever is connected, as settings open on it.
    pub(super) fn list(&mut self) {
        self.listed = true;
    }

    pub(super) fn new(
        bots: Entity<Bots>,
        sidebar: &Entity<SidebarView>,
        projects: &Entity<Projects>,
        workspaces: &Entity<Workspaces>,
        open: OpenBot,
        cx: &mut Context<'_, SettingsView>,
    ) -> Self {
        let changes = cx.observe(&bots, |this, bots, cx| {
            // One just added comes in unfolded: who may use it is next.
            this.bot.unfolded.extend(bots.read(cx).channels_adding());
            cx.notify();
        });
        Self {
            bots,
            sidebar: sidebar.clone(),
            projects: projects.clone(),
            workspaces: workspaces.clone(),
            open,
            unfolded: HashSet::new(),
            listed: false,
            _changes: changes,
        }
    }
}

impl SettingsView {
    /// The page, once a connected machine can keep a bot.
    pub(super) fn bot_page(&mut self, cx: &mut Context<'_, Self>) -> Option<Destination> {
        self.bot.listed |= self.bot.bots.read(cx).any_kept();
        if !self.bot.listed {
            return None;
        }
        let machine = self.machine(cx);
        let machines = self.machine_list.read(cx);
        let picker = machine_picker(machines, &machine, cx.entity().downgrade());
        let unreachable = unreachable_section(machines, &machine);
        let bots = self.bot.bots.read(cx);
        let page = Destination::new("Bot", Lucide::MessageSquare).tools(picker);
        if let Some(status) = unreachable {
            return Some(page.group(status));
        }
        let said = |text: String| SettingItem::new("Status", value(text, Tone::Muted));
        Some(
            page.group(match bots.listing(&machine) {
                Some(Listing::Reading) | None => {
                    Section::new().item(said("Loading…".to_owned())).reading()
                }
                Some(Listing::Failed(why)) => {
                    Section::new().item(said(format!("Couldn't read: {why}")))
                }
                Some(Listing::TooOld) => {
                    let text = format!(
                        "Update Rho on {} to add a bot here.",
                        pull_requests::on(&machine)
                    );
                    Section::new().item(outdated_item("bot-too-old", text, &machine))
                }
                Some(Listing::Read(None)) => Section::new().item(self.no_bot(&machine)),
                Some(Listing::Read(Some(bot))) => Section::new()
                    .item(
                        BotRow {
                            bots: self.bot.bots.clone(),
                            machine: machine.clone(),
                            bot: bot.clone(),
                            open: Rc::clone(&self.bot.open),
                        }
                        .item(),
                    )
                    .items(
                        bot.discord
                            .iter()
                            .flat_map(|on| &on.channels)
                            .map(|channel| {
                                let view = cx.entity().downgrade();
                                ChannelRow::new(&self.bot, &machine, channel, view).item()
                            }),
                    )
                    .items((bot.discord.iter()).map(|_| self.add_channel(&machine))),
            }),
        )
    }

    /// The button under the channels that adds one.
    fn add_channel(&self, machine: &MachineId) -> SettingItem {
        let (bots, machine) = (self.bot.bots.clone(), machine.clone());
        SettingItem::render(move |_, _, cx| {
            let (bots, machine) = (bots.clone(), machine.clone());
            let add = Button::new("bot-add-channel")
                .outline()
                .with_size(TOOL)
                .icon(Lucide::Plus)
                .label("Add channel…")
                .on_click(move |_, window, cx| add_channel(&bots, &machine, window, cx));
            channel::ruled(cx).child(h_flex().pl_7().child(add))
        })
    }

    fn no_bot(&self, machine: &MachineId) -> SettingItem {
        let (bots, machine) = (self.bot.bots.clone(), machine.clone());
        SettingItem::new(
            "No bot",
            SettingField::<SharedString>::render(move |options, _, _| {
                let (bots, machine) = (bots.clone(), machine.clone());
                Button::new("bot-add")
                    .outline()
                    .with_size(options.size())
                    .label("Add bot…")
                    .on_click(move |_, window, cx| {
                        add::open(&bots, &machine, window, cx);
                    })
            }),
        )
    }

    /// Unfolds `channel`, or folds it.
    fn toggle_channel(&mut self, machine: &MachineId, channel: &str, cx: &mut Context<'_, Self>) {
        let key = (machine.clone(), channel.to_owned());
        if !self.bot.unfolded.remove(&key) {
            self.bot.unfolded.insert(key);
        }
        cx.notify();
    }
}

/// Offers the channels the bot can see and doesn't answer in yet.
fn add_channel(bots: &Entity<Bots>, machine: &MachineId, window: &mut Window, cx: &mut App) {
    let (state, of) = (bots.clone(), machine.clone());
    pick::open(
        bots,
        machine,
        "Search channels",
        "No channels to add",
        window,
        cx,
        async move |daemon, cx| {
            let visible = daemon.bot_channels().await?;
            Ok(cx
                .update(|_, cx| {
                    let bots = state.read(cx);
                    let new = visible
                        .into_iter()
                        .filter(|channel| bots.channel(&of, &channel.id).is_none());
                    new.map(|channel| Choice {
                        icon: Lucide::Hash,
                        label: channel.name.clone().into(),
                        detail: Some(channel.server.name.into()),
                        tag: None,
                        id: channel.id.clone(),
                        channel: channel.id,
                        change: BotChannelChange::Add,
                    })
                    .collect()
                })
                .unwrap_or_default())
        },
    );
}

/// The bot's own row: its name, how its connection stands, and what can be
/// done to it.
struct BotRow {
    bots: Entity<Bots>,
    machine: MachineId,
    bot: Bot,
    open: OpenBot,
}

impl BotRow {
    fn item(self) -> SettingItem {
        let keywords = [self.bot.name.clone().into(), SharedString::from("Discord")];
        SettingItem::render(move |options, _, cx| self.render(options, cx)).keywords(keywords)
    }

    fn render(&self, options: &RenderOptions, cx: &App) -> AnyElement {
        let theme = cx.theme();
        let connection = self.bot.discord.as_ref().map(|discord| &discord.connection);
        let (status, why) = match connection {
            None => ("Not on Discord", None),
            Some(BotConnection::Connecting) => ("Discord · Connecting…", None),
            Some(BotConnection::Connected) => ("Discord · Connected", None),
            Some(BotConnection::Offline { message }) => ("Discord · Offline", Some(message)),
            // Not only its token may be why, so that is left to the message.
            Some(BotConnection::Refused { message }) => ("Discord · Not connected", Some(message)),
            // A kind a newer rho sends.
            Some(_) => ("Discord · Not connected", None),
        };
        let color = match why {
            Some(_) => theme.danger,
            None => theme.muted_foreground,
        };
        let name = SharedString::from(self.bot.name.clone());
        let narrow = options.layout().is_vertical();
        let line = h_flex()
            .h_6()
            .gap(space::SIBLING)
            .child(
                Button::new("bot-open")
                    .text()
                    .min_w_0()
                    .accessibility_label(format!("Message {name}"))
                    .child(div().truncate().font_semibold().child(name.clone()))
                    .on_click({
                        let (open, machine) = (Rc::clone(&self.open), self.machine.clone());
                        move |_, window, cx| {
                            window.close_dialog(cx);
                            open(&machine, None, window, cx);
                        }
                    }),
            )
            .child(
                div()
                    .id("bot-status")
                    .test_support()
                    .aria_label(status)
                    .flex_shrink_0()
                    .text_color(color)
                    .child(status),
            );
        let body = v_flex()
            .flex_1()
            .min_w_0()
            .gap(space::PART)
            .child(line)
            .children(why.cloned().map(|why| {
                div()
                    .id("bot-why")
                    .test_support()
                    .aria_label(why.clone())
                    .text_color(theme.muted_foreground)
                    .child(why)
            }))
            // Kit would stretch it over the row.
            .children(
                self.button()
                    .filter(|_| narrow)
                    .map(|button| h_flex().child(button)),
            );
        let mark = face(self.bot.face, rems(1.5));
        let end = h_flex()
            .gap(space::SIBLING)
            .children(self.button().filter(|_| !narrow))
            .child(self.menu());
        head(mark, body, end)
            .id("bot-row")
            .test_support()
            .aria_label(name)
            .into_any_element()
    }

    /// What the bot needs before it can answer.
    fn button(&self) -> Option<Button> {
        let button = |id: &'static str| Button::new(id).outline().with_size(TOOL);
        let Some(discord) = &self.bot.discord else {
            let add = self.asks_token();
            return Some(
                button("bot-add-discord")
                    .label("Add to Discord…")
                    .on_click(move |_, window, cx| add(window, cx)),
            );
        };
        if matches!(discord.connection, BotConnection::Refused { .. }) {
            let replace = self.asks_token();
            return Some(
                button("bot-new-token")
                    .label("Replace token…")
                    .on_click(move |_, window, cx| replace(window, cx)),
            );
        }
        let invite = discord.invite.clone();
        // On no server yet, it has no channels to add.
        let connected = discord.connection == BotConnection::Connected;
        (connected && discord.servers.is_empty()).then(|| {
            button("bot-invite")
                .label("Add to server")
                .on_click(move |_, _, cx| cx.open_url(&invite))
        })
    }

    /// Asks for its token on Discord: its first there, or another.
    fn asks_token(&self) -> impl Fn(&mut Window, &mut App) + 'static {
        let (bots, machine, name) = (
            self.bots.clone(),
            self.machine.clone(),
            self.bot.name.clone(),
        );
        let of = match self.bot.discord {
            Some(_) => Token::Replaces(name),
            None => Token::PutsOnDiscord(name),
        };
        move |window, cx| token::open(&bots, &machine, &of, window, cx)
    }

    fn menu(&self) -> impl IntoElement {
        let on_discord = self.bot.discord.as_ref().map(|discord: &BotDiscord| {
            let invite = discord.invite.clone();
            (invite, Rc::new(self.asks_token()))
        });
        let (bots, machine, name) = (
            self.bots.clone(),
            self.machine.clone(),
            self.bot.name.clone(),
        );
        let consequence = match self.bot.discord {
            Some(_) => "Its token and its channels here are removed.",
            None => "This can't be undone.",
        };
        let remove = Rc::new(move |window: &mut Window, cx: &mut App| {
            let (bots, machine) = (bots.clone(), machine.clone());
            Confirmation {
                icon: Lucide::Trash,
                stakes: Stakes::Loss,
                title: format!("Remove {name}?").into(),
                consequence: consequence.into(),
                confirm: "Remove".into(),
            }
            .ask(window, cx, move |window, cx| {
                bots.update(cx, |bots, cx| bots.remove(&machine, window, cx));
            });
        });
        more_button("bot-menu".into(), &self.bot.name)
            .with_size(TOOL)
            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                let remove = Rc::clone(&remove);
                menu.when_some(on_discord.clone(), |menu, (invite, replace)| {
                    menu.item(
                        PopupMenuItem::new("Add to server")
                            .on_click(move |_, _, cx| cx.open_url(&invite)),
                    )
                    .item(
                        PopupMenuItem::new("Replace token…")
                            .on_click(move |_, window, cx| replace(window, cx)),
                    )
                })
                .item(
                    PopupMenuItem::new("Remove…").on_click(move |_, window, cx| remove(window, cx)),
                )
            })
    }
}

/// How the bot and each channel head: a `mark` as wide as a small button,
/// the `body` with the name on its first line, and the `end` on that line,
/// all as tall as small buttons there.
fn head(mark: impl IntoElement, body: impl IntoElement, end: impl IntoElement) -> Div {
    h_flex()
        .w_full()
        .items_start()
        .gap(space::PART)
        .text_sm()
        .child(mark)
        .child(body)
        .child(end)
}

/// The page a row changes.
type View = WeakEntity<SettingsView>;
