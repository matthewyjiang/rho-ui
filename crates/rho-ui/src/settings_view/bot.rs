//! The Bots page: the bot, on whichever machine it lives, which people @ in
//! Discord (see [`crate::bot`]), how it stands, and the channels it answers
//! in, each of which opens a page of its own ([`ChannelPage`]). The daemon
//! pushes every change but a channel's lead, which is read again as its
//! channel changes ([`Bots::follow_lead`]), and its model, which its session
//! has ([`ChannelModel`]).

mod add;
mod channel;
mod delete;
mod look;
mod pick;
mod token;

pub(crate) use add::edit as edit_bot;

use std::rc::Rc;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    setting::{RenderOptions, SelectIndex, SettingField, SettingItem},
    v_flex, ActiveTheme as _, AxisExt as _, Disableable as _, Icon, Sizable as _, StyledExt as _,
    WindowExt as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, rems, Anchor, AnyElement, App, AppContext as _, Context, Div, Entity,
    InteractiveElement as _, IntoElement, ParentElement as _, Rems, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, WeakEntity, Window,
};
use rho_ui_core::{Bot, BotChannel, BotChannelChange, BotConnection, BotDiscord, SessionId};

use super::{
    controls::more_button,
    navigation::{add_button, refresh_button},
    outdated_item, unreachable_section, Destination, Detail, Section, SettingsView, Tab, Tone,
};
use crate::{
    app::ChannelSessions,
    bot::{BotKey, Bots, KnownBot, Listing},
    bot_face::{face, Portrait},
    design::{space, FIELD},
    machines::{unreachable_note, MachineId, MachineStatus, MachineTag, Machines},
    menus::DropdownMenu as _,
    projects::Projects,
    pull_requests,
    settings::Settings,
    sidebar::SidebarView,
    workspaces::Workspaces,
};
pub(super) use channel::ChannelPage;
use channel::{ChannelModel, ChannelSettings};
use pick::Choice;
use token::Token;

/// Opens the private chat of a machine's bot, or the session that answers in
/// a channel, by the channel's id.
pub(crate) type OpenBot = Rc<dyn Fn(&BotKey, Option<&str>, &mut Window, &mut App)>;

/// What the page reads.
pub(super) struct BotFields {
    bots: Entity<Bots>,
    /// The listed sessions: the leads whose notes the bot may read, or that
    /// may get its work.
    sidebar: Entity<SidebarView>,
    /// The machines' home folders.
    workspaces: Entity<Workspaces>,
    projects: Entity<Projects>,
    machines: Entity<Machines>,
    open: OpenBot,
    sessions: ChannelSessions,
    /// The channel added last, until its page opens: who may use it is next.
    /// Its bot may have it only after Rho's answer.
    adding: Option<(BotKey, String)>,
    _changes: [Subscription; 2],
}

impl BotFields {
    #[expect(clippy::too_many_arguments, reason = "what the page reads, each once")]
    pub(super) fn new(
        bots: Entity<Bots>,
        sidebar: &Entity<SidebarView>,
        projects: &Entity<Projects>,
        workspaces: &Entity<Workspaces>,
        machines: &Entity<Machines>,
        open: OpenBot,
        sessions: ChannelSessions,
        window: &mut Window,
        cx: &mut Context<'_, SettingsView>,
    ) -> Self {
        let changes = [
            cx.observe_in(&bots, window, |this, _, window, cx| {
                this.bots_changed(window, cx);
                cx.notify();
            }),
            // A project's name and icon, once read.
            cx.observe(workspaces, |this, _, cx| {
                if matches!(this.detail, Some(Detail::Channel(_))) {
                    cx.notify();
                }
            }),
        ];
        Self {
            bots,
            sidebar: sidebar.clone(),
            projects: projects.clone(),
            workspaces: workspaces.clone(),
            machines: machines.clone(),
            open,
            sessions,
            adding: None,
            _changes: changes,
        }
    }
}

fn bot_hosts(machines: &Machines, selected: Option<&MachineId>, cx: &App) -> Vec<MachineId> {
    let mut hosts: Vec<_> = machines
        .iter()
        .map(|machine| (machine.id.clone(), machine.label.to_lowercase()))
        .collect();
    // A browser doesn't list the machines reached over a bridge.
    for remote in &cx.global::<Settings>().machines {
        let id = remote.id();
        if machines.get(&id).is_none() {
            hosts.push((id, remote.shown_label().to_lowercase()));
        }
    }
    if let Some(selected) = selected {
        hosts.sort_by(|(a, left), (b, right)| (a != selected, left).cmp(&(b != selected, right)));
    }
    hosts.into_iter().map(|(id, _)| id).collect()
}

enum RosterStatus {
    Loading,
    Failed(String),
    Listed(MachineId),
    Offline,
}

/// Older machines can only keep the first bot. Wait until we know there
/// isn't already one elsewhere, including on a machine that's away.
fn availability(
    bots: &Bots,
    machines: &Machines,
    hosts: &[MachineId],
) -> (Vec<MachineId>, RosterStatus) {
    let ids = || hosts.iter().filter(|id| machines.get(id).is_some());
    let loading = ids().any(|id| match bots.listing(id) {
        Some(listing) => matches!(listing, Listing::Reading),
        None => {
            machines.status(id) == Some(&MachineStatus::Connecting)
                && machines.said_outage(id).is_none()
        }
    });
    let failed = ids().find_map(|id| match bots.listing(id) {
        Some(Listing::Failed(why)) => Some(why),
        _ => None,
    });
    let known = hosts.iter().any(|id| {
        !matches!(bots.listing(id), Some(Listing::TooOld)) && bots.keys(id).next().is_some()
    });
    let first = !known && !loading && failed.is_none();
    let can: Vec<_> = ids()
        .filter(|id| {
            let Some(Listing::Read(roster)) = bots.listing(id) else {
                return false;
            };
            (first && roster.is_empty())
                || bots
                    .daemon(id)
                    .is_some_and(|daemon| daemon.info().multiple_bots())
        })
        .cloned()
        .collect();
    let status = if let Some(why) = failed {
        RosterStatus::Failed(format!("Couldn't read: {why}"))
    } else if loading {
        RosterStatus::Loading
    } else if let Some(id) = ids().find(|id| bots.listing(id).is_some()) {
        RosterStatus::Listed(id.clone())
    } else {
        RosterStatus::Offline
    };
    (can, status)
}

pub(crate) fn new_bot(
    bots: &Entity<Bots>,
    machines: &Entity<Machines>,
    window: &mut Window,
    cx: &mut App,
) {
    let (known, hosts) = (bots.read(cx), machines.read(cx));
    let ids = bot_hosts(hosts, None, cx);
    let (can, status) = availability(known, hosts, &ids);
    if !can.is_empty() {
        return add::open(bots, machines, &can, window, cx);
    }
    let why = match status {
        RosterStatus::Loading => "Loading…".to_owned(),
        RosterStatus::Failed(why) => why,
        RosterStatus::Listed(id) => update_for_bot(&id),
        RosterStatus::Offline => "Not connected".to_owned(),
    };
    crate::failure::explain(why, window, cx);
}

impl SettingsView {
    /// Opens on the channels of `bot`, or the page of its only one.
    pub(super) fn start_on_channels(
        &mut self,
        bot: &BotKey,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let channels: Vec<_> = self.bot.bots.read(cx).channels(bot).cloned().collect();
        if let [only] = &channels[..] {
            self.open_channel(bot, only, window, cx);
        } else {
            self.start_on(Tab::Bots, cx);
            self.show_bot(bot, cx);
        }
    }

    /// Scrolls the page to `bot`.
    pub(super) fn show_bot(&self, bot: &BotKey, cx: &mut Context<'_, Self>) {
        let hosts = bot_hosts(self.machine_list.read(cx), Some(&self.machine(cx)), cx);
        let bots = self.bot.bots.read(cx);
        let before = (hosts.iter().flat_map(|host| bots.keys(host)))
            .take_while(|key| *key != bot)
            .filter_map(|key| self.shown_bot(key, cx));
        let section = before.map(|sections| sections.len()).sum();
        self.scroll_to_section(section, cx);
    }

    fn scroll_to_section(&self, section: usize, cx: &mut Context<'_, Self>) {
        self.panel.update(cx, |panel, cx| {
            let index = SelectIndex {
                page_ix: Tab::Bots.index(),
                group_ix: Some(section),
            };
            panel.set_selected_index(index, cx);
        });
    }

    /// Opens the page of `channel`.
    fn open_channel(
        &mut self,
        bot: &BotKey,
        channel: &BotChannel,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.choose(Tab::Bots, window, cx);
        self.scroll_to_section(0, cx);
        self.detail = Some(Detail::Channel(ChannelPage::new(bot, channel)));
        (self.bot.bots).update(cx, |bots, cx| bots.read_lead(bot, &channel.id, cx));
        self.follow_channel(window, cx);
    }

    fn bots_changed(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let bots = self.bot.bots.read(cx);
        // Rho can list a channel before it answers that it is added.
        let adding = bots
            .channels_adding()
            .find(|(key, id)| bots.channel(key, id).is_none());
        self.bot.adding = adding.or(self.bot.adding.take());
        let added = self.bot.adding.as_ref();
        let added = added.and_then(|(key, id)| Some((key.clone(), bots.channel(key, id)?.clone())));
        if let Some((key, channel)) = added {
            self.bot.adding = None;
            if self.detail.is_none() && Tab::selected(&self.panel, cx) == Tab::Bots {
                self.open_channel(&key, &channel, window, cx);
            }
        } else if let Some(Detail::Channel(page)) = &self.detail {
            let (key, id) = (page.key.clone(), page.id.clone());
            (self.bot.bots).update(cx, |bots, cx| bots.follow_lead(&key, &id, cx));
            self.follow_channel(window, cx);
        }
    }

    /// Has the channel's page show its model, read afresh once another
    /// session answers there, or its machine connected again, and the
    /// projects it lists by their names.
    fn follow_channel(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(Detail::Channel(page)) = &mut self.detail else {
            return;
        };
        let bots = self.bot.bots.read(cx);
        let Some(channel) = bots.channel(&page.key, &page.id).cloned() else {
            return;
        };
        // Only a connected machine has a client for its bot.
        let daemon = (bots.client(&page.key)).and_then(|_| bots.daemon(&page.key.machine));
        let before = page.model.take();
        page.model = daemon.map(|daemon| {
            let session = channel.session.clone().map(SessionId::from);
            let kept = before.filter(|model| {
                model.update(cx, |model, _| model.goes_on(&daemon, session.as_ref()))
            });
            kept.unwrap_or_else(|| {
                let (sessions, key) = (self.bot.sessions.clone(), page.key.clone());
                cx.new(|cx| ChannelModel::new(sessions, key, &channel, daemon, window, cx))
            })
        });
        let places: Vec<_> = (channel.can_read.iter())
            .filter(|folder| folder.lead.is_none())
            .map(|folder| self.bot.place_of(&page.key, folder, cx))
            .collect();
        self.bot.workspaces.update(cx, |workspaces, cx| {
            for place in places {
                workspaces.index(&place, cx);
            }
        });
    }

    /// The page of the channel open, if one is: how its bot stands while its
    /// machine is away. `None` once it is gone, which closes it.
    fn channel_page(&mut self, cx: &mut Context<'_, Self>) -> Option<Destination> {
        let Some(Detail::Channel(page)) = &mut self.detail else {
            return None;
        };
        let bots = self.bot.bots.read(cx);
        if let Some(channel) = bots.channel(&page.key, &page.id) {
            page.update(channel);
            let revision = bots.revision(&page.key);
            let channel = ChannelSettings::new(&self.bot, &page.key, channel, revision);
            return Some(channel.page(page.model.clone()));
        }
        let key = page.key.clone();
        let away = if bots.bot(&key).is_none() {
            self.shown_bot(&key, cx)
        } else {
            None
        };
        if away.is_none() {
            self.detail = None;
        }
        Some(Destination::new().groups(away?))
    }

    pub(super) fn bots_page(&mut self, cx: &mut Context<'_, Self>) -> Destination {
        match self.channel_page(cx) {
            Some(page) => page,
            None => self.bot_list(cx),
        }
    }

    /// Keep bots on other hosts in reach, with the selected host first.
    fn bot_list(&self, cx: &Context<'_, Self>) -> Destination {
        let bots = self.bot.bots.read(cx);
        let machines = self.machine_list.read(cx);
        let hosts = bot_hosts(machines, Some(&self.machine(cx)), cx);
        let shown: Vec<_> = hosts
            .iter()
            .flat_map(|id| bots.keys(id))
            .filter_map(|key| self.shown_bot(key, cx))
            .collect();
        // Only listed hosts can answer requests or take a new bot.
        let ids = || hosts.iter().filter(|id| machines.get(id).is_some());
        let mut page = Destination::new();
        let mut held = Vec::new();
        let (can, status) = availability(bots, machines, &hosts);
        let can_add = !can.is_empty();
        if can_add {
            page = page.action(&["Add a bot"], self.add_bot(can));
        }
        if let RosterStatus::Failed(_) = status {
            let bots = self.bot.bots.clone();
            page = page.tools(move |_, _| {
                let bots = bots.clone();
                let refresh = refresh_button("bot-refresh");
                h_flex().child(refresh.on_click(move |_, _, cx| {
                    bots.update(cx, Bots::read_failed_again);
                }))
            });
        }
        for machine in ids() {
            let Some(Listing::Read(roster)) = bots.listing(machine) else {
                continue;
            };
            for (id, entry) in roster {
                let Some(why) = entry
                    .removal_waits
                    .as_deref()
                    .filter(|_| entry.bot.is_none())
                else {
                    continue;
                };
                let on = machines.tag(machine).map(|tag| tag.label);
                let key = BotKey {
                    machine: machine.clone(),
                    id: id.clone(),
                };
                let line = NotDeleted::new(&key, on, why);
                held.push(
                    SettingItem::render(move |_, _, cx| line.render(cx)).keywords(["Status"]),
                );
            }
        }
        if !shown.is_empty() {
            page = page.groups(shown.into_iter().flatten());
            return if held.is_empty() {
                page
            } else {
                page.group(Section::new().items(held))
            };
        }
        let said = |text: String| {
            let text = SharedString::from(text);
            SettingItem::new(
                "Status",
                SettingField::render(move |_, _, cx| {
                    Tone::Muted
                        .text(text.clone(), cx)
                        .id("bot-list-status")
                        .test_support()
                        .aria_label(text.clone())
                }),
            )
        };
        let one = |item| Section::new().item(item);
        let reading = || one(said("Loading…".to_owned())).reading();
        let section = match status {
            RosterStatus::Loading => reading(),
            RosterStatus::Failed(why) => one(said(why)),
            RosterStatus::Listed(_) if can_add || !held.is_empty() => {
                one(said("No bot".to_owned()))
            }
            RosterStatus::Listed(machine) => one(too_old(&machine)),
            RosterStatus::Offline => ids()
                .find_map(|id| unreachable_section(machines, id))
                .unwrap_or_else(reading),
        };
        page.group(section.items(held))
    }

    /// The bot `key` and then its channels, or, while the machine is away,
    /// the one it had; `None` where it has none, or none is known.
    fn shown_bot(&self, key: &BotKey, cx: &Context<'_, Self>) -> Option<Vec<Section>> {
        let machines = self.machine_list.read(cx);
        let bots = self.bot.bots.read(cx);
        let machine = &key.machine;
        let settings = cx.global::<Settings>();
        let unlisted = settings.machine(machine.as_str());
        let unlisted = unlisted.filter(|_| machines.get(machine).is_none());
        let tag = match unlisted {
            Some(remote) => Some(MachineTag {
                label: remote.shown_label().into(),
                icon: settings.icon(machine),
                asleep: false,
            }),
            None => machines.tag(machine),
        };
        let (why, update) = match bots.listing(machine) {
            Some(Listing::Read(state)) => {
                let state = state.get(&key.id)?;
                let bot = state.bot.as_ref()?;
                let channels: Vec<_> = (bots.channels(key))
                    .map(|channel| {
                        ChannelSettings::new(&self.bot, key, channel, bots.revision(key))
                            .row(cx.entity().downgrade())
                    })
                    .collect();
                let mut named = bot.clone();
                named.name = bots.label(machine, key.id.as_ref(), &bot.name);
                let row = BotRow {
                    revision: bots.revision(key),
                    bots: self.bot.bots.clone(),
                    machine: key.clone(),
                    tag,
                    bot: named,
                    removal_waits: state.removal_waits.clone(),
                    open: Rc::clone(&self.bot.open),
                };
                // Found with its channels: two may answer in one.
                let found = channels.iter().flat_map(|(_, words)| words.clone());
                let mut sections = vec![Section::new().rows([row.item(found)])];
                if bot.discord.is_some() {
                    let channels = channels.into_iter().map(|(row, _)| row);
                    let named = Section::named("Channels")
                        .action(&["Add a channel"], self.add_channel(key))
                        .rows(channels);
                    sections.push(named);
                }
                return Some(sections);
            }
            Some(Listing::Failed(why)) => (Some(format!("Couldn't read: {why}")), None),
            Some(Listing::TooOld) => return None,
            Some(Listing::Reading) => (Some("Loading…".to_owned()), None),
            // Its row in the sidebar has the cause.
            None => match machines.status(machine) {
                Some(MachineStatus::Connecting) if machines.said_outage(machine).is_none() => {
                    (Some("Connecting…".to_owned()), None)
                }
                Some(MachineStatus::Ready { .. }) => (Some("Loading…".to_owned()), None),
                Some(MachineStatus::OlderRho { .. }) => {
                    let why = unreachable_note(machines, machine);
                    (
                        None,
                        why.map(|why| outdated_item("machine-too-old", why, machine)),
                    )
                }
                _ => (Some("Not connected".to_owned()), None),
            },
        };
        let mut bot = bots.last_known(key)?.clone();
        bot.name = bots.label(machine, key.id.as_ref(), &bot.name).into();
        let row = away_row(key.clone(), bot, tag, why.map(Into::into));
        Some(vec![Section::new().item(row).items(update)])
    }

    /// The button that adds a channel.
    fn add_channel(&self, machine: &BotKey) -> impl Fn(&Window, &App) -> Button + 'static {
        let (bots, machine) = (self.bot.bots.clone(), machine.clone());
        move |_, cx| {
            let (bots, machine) = (bots.clone(), machine.clone());
            let waits = bots.read(cx).removal_waits(&machine).is_some();
            add_to_section(machine.element("bot-add-channel"), "Add channel…")
                .disabled(waits)
                .on_click(move |_, window, cx| add_channel(&bots, &machine, window, cx))
        }
    }

    /// What adds a bot, on one of the machines that `can` keep it now.
    fn add_bot(&self, can: Vec<MachineId>) -> impl Fn(&Window, &App) -> Button + 'static {
        let (bots, machines) = (self.bot.bots.clone(), self.machine_list.clone());
        let can = Rc::<[_]>::from(can);
        move |window, cx| {
            let (bots, machines, can) = (bots.clone(), machines.clone(), Rc::clone(&can));
            add_button("bot-add", "Add bot…", window, cx)
                .with_size(FIELD)
                .on_click(move |_, window, cx| add::open(&bots, &machines, &can, window, cx))
        }
    }
}

/// Offers the channels the bot can see and doesn't answer in yet.
fn add_channel(bots: &Entity<Bots>, machine: &BotKey, window: &mut Window, cx: &mut App) {
    let (state, of) = (bots.clone(), machine.clone());
    pick::open(
        bots,
        machine,
        pick::Words {
            placeholder: "Search channels",
            nothing: "No channels to add",
            note: None,
        },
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
                        machine: None,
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

/// That Rho on `machine` is too old for a bot, with what updates it.
fn update_for_bot(machine: &MachineId) -> String {
    let on = pull_requests::on(machine);
    format!("Update Rho on {on} to add a bot here.")
}

fn too_old(machine: &MachineId) -> SettingItem {
    outdated_item("bot-too-old", update_for_bot(machine), machine)
}

/// The row of `bot` as it was last, and `why` it isn't known as it is.
fn away_row(
    key: BotKey,
    bot: KnownBot,
    tag: Option<MachineTag>,
    why: Option<SharedString>,
) -> SettingItem {
    let keywords = [bot.name.clone()];
    SettingItem::render(move |_, _, cx| {
        let theme = cx.theme();
        let name = div().min_w_0().font_semibold().child(bot.name.clone());
        let on = tag.clone().map(|tag| on_machine(tag, cx));
        let why = why.clone().map(|why| {
            div()
                .id(key.element("bot-away"))
                .test_support()
                .aria_label(why.clone())
                .text_color(theme.muted_foreground)
                .child(why)
        });
        let under = [
            on.map(IntoElement::into_any_element),
            why.map(IntoElement::into_any_element),
        ];
        let mark = face(Portrait::new(bot.face, bot.look.as_ref()), FACE);
        bot_head(mark, name, div(), under)
            .id(key.element("bot-row"))
            .test_support()
            .aria_label(bot.name.clone())
    })
    .keywords(keywords)
}

/// That something removed of a machine's bot isn't deleted yet, and why, in
/// Rho's words. Rho keeps trying.
struct NotDeleted {
    id: SharedString,
    text: SharedString,
}

impl NotDeleted {
    /// Says it of `machine`, by its name `on` where that isn't plain.
    fn new(machine: &BotKey, on: Option<SharedString>, why: &str) -> Self {
        let on = on.map_or_default(|on| format!(" on {on}"));
        Self {
            id: machine.element(&format!("bot-not-deleted-{}", machine.machine.as_str())),
            text: format!("Not all deleted yet{on}: {why}").into(),
        }
    }

    fn render(&self, cx: &App) -> impl IntoElement {
        let text = self.text.clone();
        h_flex()
            .id(self.id.clone())
            .test_support()
            .aria_label(text.clone())
            .items_start()
            .gap(space::PART)
            .text_sm()
            .text_color(cx.theme().warning)
            // As tall as its first line, to stay beside it.
            .child(
                h_flex()
                    .h_5()
                    .child(Icon::new(Lucide::TriangleAlert).small()),
            )
            .child(div().min_w_0().child(text))
    }
}

/// Which machine a bot lives on, beside its name.
fn on_machine(tag: MachineTag, cx: &App) -> Div {
    tag.element("bot-on".into(), Some(pick::MACHINE_WIDTH), cx.theme())
}

/// A button that adds to a section, for the line of its title.
fn add_to_section(id: SharedString, label: &'static str) -> Button {
    Button::new(id)
        .outline()
        .with_size(FIELD)
        .icon(Lucide::Plus)
        .label(label)
}

/// The size of the face before a bot's name.
const FACE: Rems = rems(1.5);

/// The bot's own row: its name, how its connection stands unless that is
/// well, and what can be done to it.
struct BotRow {
    revision: std::rc::Weak<()>,
    bots: Entity<Bots>,
    machine: BotKey,
    /// That machine, where there are several.
    tag: Option<MachineTag>,
    bot: Bot,
    /// Why something of it isn't deleted yet.
    removal_waits: Option<String>,
    open: OpenBot,
}

fn current(revision: &std::rc::Weak<()>, window: &mut Window, cx: &mut App) -> bool {
    if revision.upgrade().is_some() {
        return true;
    }
    crate::failure::explain("This bot changed. Try again.", window, cx);
    false
}

impl BotRow {
    /// The row, found by what of it was `found` too.
    fn item(self, found: impl IntoIterator<Item = SharedString>) -> SettingItem {
        let keywords = [self.bot.name.clone().into(), "Discord".into()];
        // Only its end is a row's: nothing is above it but the page's title.
        SettingItem::render(move |options, _, cx| {
            div().mb(-space::SIBLING).child(self.render(options, cx))
        })
        .keywords(keywords.into_iter().chain(found))
    }

    fn render(&self, options: &RenderOptions, cx: &App) -> AnyElement {
        let theme = cx.theme();
        let connection = self.bot.discord.as_ref().map(|discord| &discord.connection);
        let (status, why) = match connection {
            None => (Some("Not on Discord"), None),
            Some(BotConnection::Connecting) => (Some("Discord · Connecting…"), None),
            Some(BotConnection::Connected) => (None, None),
            Some(BotConnection::Offline { message }) => (Some("Discord · Offline"), Some(message)),
            // Not only its token may be why, so that is left to the message.
            Some(BotConnection::Refused { message }) => {
                (Some("Discord · Not connected"), Some(message))
            }
            // A kind a newer rho sends.
            Some(_) => (Some("Discord · Not connected"), None),
        };
        let color = match why {
            Some(_) => theme.danger,
            None => theme.muted_foreground,
        };
        let on = self.tag.clone().map(|tag| on_machine(tag, cx));
        let status = status.map(|status| {
            div()
                .id(self.machine.element("bot-status"))
                .test_support()
                .aria_label(status)
                .text_color(color)
                .child(status)
        });
        let facts = (status.is_some() || on.is_some()).then(|| {
            h_flex()
                .flex_wrap()
                .gap_x(space::SIBLING)
                .children(status)
                .children(on)
                .into_any_element()
        });
        // Beside the name it would leave that little room.
        let narrow = options.layout().is_vertical();
        let (below, beside) = if narrow {
            (self.button(), None)
        } else {
            (None, self.button())
        };
        let under = [
            facts,
            why.cloned().map(|why| {
                div()
                    .id(self.machine.element("bot-why"))
                    .test_support()
                    .aria_label(why.clone())
                    .text_color(theme.muted_foreground)
                    .child(why)
                    .into_any_element()
            }),
            (self.bot.discord.as_ref())
                .and_then(|on| on.picture_waits.clone())
                .map(|why| {
                    div()
                        .id(self.machine.element("bot-picture-waits"))
                        .test_support()
                        .aria_label(why.clone())
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child(why)
                        .into_any_element()
                }),
            (self.removal_waits.as_deref()).map(|why| {
                NotDeleted::new(&self.machine, None, why)
                    .render(cx)
                    .into_any_element()
            }),
            // Kit would stretch it over the row.
            below.map(|button| h_flex().child(button).into_any_element()),
        ];
        let end = h_flex()
            .flex_shrink_0()
            .gap(space::SIBLING)
            .children(beside)
            .when(self.bots.read(cx).can_edit_look(&self.machine), |end| {
                end.child(self.edit())
            })
            .child(self.menu());
        let mark = face(Portrait::from(&self.bot), FACE);
        bot_head(mark, self.title(), end, under)
            .id(self.machine.element("bot-row"))
            .test_support()
            .aria_label(self.bot.name.clone())
            .into_any_element()
    }

    /// Its name, which opens its Rho chat.
    fn title(&self) -> Button {
        let name = SharedString::from(self.bot.name.clone());
        let (open, machine) = (Rc::clone(&self.open), self.machine.clone());
        Button::new(self.machine.element("bot-open"))
            .text()
            // Kit keeps a button as wide as its label.
            .flex_shrink(1.)
            .min_w_0()
            .accessibility_label(format!("Message {name}"))
            .child(
                div()
                    .min_w_0()
                    .whitespace_normal()
                    .font_semibold()
                    .child(name),
            )
            .on_click(move |_, window, cx| {
                window.close_dialog(cx);
                open(&machine, None, window, cx);
            })
    }

    /// What the bot needs before it can answer.
    fn button(&self) -> Option<Button> {
        let button = |id: &'static str| {
            Button::new(self.machine.element(id))
                .outline()
                .with_size(FIELD)
        };
        let Some(discord) = &self.bot.discord else {
            let add = self.asks_token();
            return Some(
                button("bot-add-discord")
                    .label("Add to Discord…")
                    .disabled(self.removal_waits.is_some())
                    .on_click(move |_, window, cx| add(window, cx)),
            );
        };
        if matches!(discord.connection, BotConnection::Refused { .. }) {
            let replace = self.asks_token();
            return Some(
                button("bot-new-token")
                    .label("Replace token…")
                    .disabled(self.removal_waits.is_some())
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
        let revision = std::rc::Weak::clone(&self.revision);
        move |window, cx| {
            if current(&revision, window, cx) {
                token::open(&bots, &machine, &of, window, cx);
            }
        }
    }

    /// Opens its name and its look.
    fn edit(&self) -> Button {
        let (bots, key) = (self.bots.clone(), self.machine.clone());
        let revision = std::rc::Weak::clone(&self.revision);
        Button::new(self.machine.element("bot-edit"))
            .outline()
            .with_size(FIELD)
            .label("Edit…")
            .on_click(move |_, window, cx| {
                if current(&revision, window, cx) {
                    add::edit(&bots, &key, window, cx);
                }
            })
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
        let rename = (
            bots.clone(),
            machine.clone(),
            std::rc::Weak::clone(&self.revision),
        );
        let revision = std::rc::Weak::clone(&self.revision);
        let waits = self.removal_waits.is_some();
        let delete = Rc::new(move |part, window: &mut Window, cx: &mut App| {
            if current(&revision, window, cx) {
                delete::ask(&bots, &machine, part, &name, window, cx);
            }
        });
        more_button(self.machine.element("bot-menu"), &self.bot.name)
            .with_size(FIELD)
            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, cx| {
                let (delete, disconnect) = (Rc::clone(&delete), Rc::clone(&delete));
                let (bots, key, revision) = rename.clone();
                menu.when(!bots.read(cx).can_edit_look(&key), |menu| {
                    menu.item(crate::menus::rename().on_click(move |_, window, cx| {
                        if current(&revision, window, cx) {
                            add::edit(&bots, &key, window, cx);
                        }
                    }))
                })
                .when_some(on_discord.clone(), |menu, (invite, replace)| {
                    menu.item(
                        crate::menus::action("Add to server", Lucide::Plus)
                            .on_click(move |_, _, cx| cx.open_url(&invite)),
                    )
                    .item(
                        crate::menus::action("Replace token…", Lucide::KeyRound)
                            .disabled(waits)
                            .on_click(move |_, window, cx| replace(window, cx)),
                    )
                    .item(
                        crate::menus::action("Disconnect Discord…", Lucide::Unlink).on_click(
                            move |_, window, cx| {
                                disconnect(delete::Part::Discord, window, cx);
                            },
                        ),
                    )
                })
                .item(crate::menus::delete().on_click(move |_, window, cx| {
                    delete(delete::Part::Bot, window, cx);
                }))
            })
    }
}

/// The row of a bot: its `name` whole beside the `end`, and what is `under`
/// it across the row.
fn bot_head(
    mark: impl IntoElement,
    name: impl IntoElement,
    end: impl IntoElement,
    under: impl IntoIterator<Item = Option<AnyElement>>,
) -> Div {
    let line = h_flex()
        .w_full()
        .items_start()
        .gap(space::SIBLING)
        .text_sm()
        // As tall as the buttons, to stay beside them.
        .child(h_flex().h_8().child(mark))
        .child(h_flex().flex_1().min_w_0().min_h_8().child(name))
        .child(end);
    let mut under = under.into_iter().flatten().peekable();
    let some = under.peek().is_some();
    v_flex()
        .w_full()
        .gap(space::PART)
        .child(line)
        .when(some, |row| {
            row.child(
                v_flex()
                    .pl(rems(FACE.0 + space::SIBLING.0))
                    .gap(space::PART)
                    .text_sm()
                    .children(under),
            )
        })
}

/// The page a channel's row opens another in.
type View = WeakEntity<SettingsView>;
