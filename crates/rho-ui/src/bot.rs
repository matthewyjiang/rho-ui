//! Each connected machine's bot, which its person chats with and people @ on
//! Discord, kept as its daemon pushes it, for Settings → Bot and the look of
//! its sessions: its private chat and those that answer in a channel.
//!
//! The bot's names are other people's text: drawn as one line, never as
//! Markdown, and told apart by their ids.

use gpui_kit::{Context, SharedString, Window};
use rho_ui_core::{
    Bot, BotChannel, BotChannelChange, BotDiscord, BotFace, BotLevel, Daemon, DaemonError,
    WorkAsker,
};

use crate::{
    failure,
    machines::{MachineId, SessionKey},
    pull_requests,
};

/// What is known of one connected machine's bot.
pub(crate) enum Listing {
    /// Its daemon is from before bots.
    TooOld,
    Reading,
    /// Why it couldn't be read.
    Failed(SharedString),
    /// The bot, if the machine has one.
    Read(Option<Bot>),
}

struct MachineBot {
    id: MachineId,
    daemon: Daemon,
    listing: Listing,
    /// The changes with no answer yet, each with its channel's id.
    asked: Vec<(String, BotChannelChange)>,
}

/// Every connected machine's bot.
#[derive(Default)]
pub(crate) struct Bots {
    machines: Vec<MachineBot>,
    /// Whether the chats show what the bot did for its answers.
    details: Details,
}

/// Whether a bot's session shows its steps, times and other output.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Details {
    #[default]
    Hidden,
    Shown,
}

/// A session of a machine's bot: its private chat, or one that answers in a
/// Discord channel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct BotSession {
    /// Its bot's, while that is known.
    pub(crate) name: Option<SharedString>,
    pub(crate) face: BotFace,
    pub(crate) seat: Seat,
    pub(crate) details: Details,
}

/// Where the bot speaks in a session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Seat {
    /// To its person alone.
    Private,
    Channel {
        /// `#agents`, while it is known.
        name: Option<SharedString>,
        /// Another session answers there now, or none does.
        over: bool,
    },
}

impl Bots {
    /// What `session` is of its machine's bot, if anything: it answers in
    /// `channel`, by id, if the list says one. It stays what it `was` while
    /// the bot isn't known, as its machine is away.
    pub(crate) fn session(
        &self,
        session: &SessionKey,
        channel: Option<&str>,
        was: Option<&BotSession>,
    ) -> Option<BotSession> {
        let known = matches!(
            self.listing(&session.machine),
            Some(Listing::Read(_) | Listing::TooOld)
        );
        if let Some(was) = was.filter(|_| !known) {
            return Some(BotSession {
                details: self.details,
                ..was.clone()
            });
        }
        let bot = self.bot(&session.machine);
        let chat = bot.and_then(|bot| bot.chat.as_ref());
        let is_chat = chat.is_some_and(|chat| chat.as_str() == session.id.as_str());
        let answers = |channel: &&BotChannel| {
            let now = channel.session.as_ref();
            now.is_some_and(|now| now.as_str() == session.id.as_str())
        };
        // The list may say so later than the bot does.
        let discord = self.discord(&session.machine);
        let now = discord.and_then(|discord| discord.channels.iter().find(answers));
        let seat = match channel.or(now.map(|channel| channel.id.as_str())) {
            Some(id) => Seat::Channel {
                name: (self.channel(&session.machine, id))
                    .map(|channel| format!("#{}", channel.name).into()),
                over: self.is_over(session),
            },
            None if is_chat => Seat::Private,
            None => return None,
        };
        Some(BotSession {
            name: bot.map(|bot| bot.name.clone().into()),
            face: bot.map_or_default(|bot| bot.face),
            seat,
            details: self.details,
        })
    }

    pub(crate) fn toggle_details(&mut self, cx: &mut Context<'_, Self>) {
        self.details = match self.details {
            Details::Hidden => Details::Shown,
            Details::Shown => Details::Hidden,
        };
        cx.notify();
    }

    fn entry(&self, machine: &MachineId) -> Option<&MachineBot> {
        self.machines.iter().find(|entry| entry.id == *machine)
    }

    fn entry_mut(&mut self, machine: &MachineId) -> Option<&mut MachineBot> {
        self.machines.iter_mut().find(|entry| entry.id == *machine)
    }

    /// What is known of `machine`'s bot, while it is connected.
    pub(crate) fn listing(&self, machine: &MachineId) -> Option<&Listing> {
        self.entry(machine).map(|entry| &entry.listing)
    }

    /// Whether `machine` said what bot it has, if any, or can't.
    pub(crate) fn is_read(&self, machine: &MachineId) -> bool {
        !matches!(self.listing(machine), Some(Listing::Reading) | None)
    }

    /// Whether any connected machine can keep one.
    pub(crate) fn any_kept(&self) -> bool {
        self.machines
            .iter()
            .any(|entry| !matches!(entry.listing, Listing::TooOld))
    }

    /// Each machine of which it is known whether it has a bot, and that.
    pub(crate) fn known(&self) -> impl Iterator<Item = (&MachineId, Option<&Bot>)> {
        self.machines
            .iter()
            .filter_map(|entry| match &entry.listing {
                Listing::Read(bot) => Some((&entry.id, bot.as_ref())),
                Listing::TooOld => Some((&entry.id, None)),
                Listing::Reading | Listing::Failed(_) => None,
            })
    }

    /// Each machine asked for its bot, with no answer yet.
    pub(crate) fn asked(&self) -> impl Iterator<Item = &MachineId> {
        let asked = (self.machines.iter()).filter(|it| matches!(it.listing, Listing::Reading));
        asked.map(|entry| &entry.id)
    }

    /// `machine`'s bot, where it is known to have one.
    pub(crate) fn bot(&self, machine: &MachineId) -> Option<&Bot> {
        match self.listing(machine) {
            Some(Listing::Read(bot)) => bot.as_ref(),
            _ => None,
        }
    }

    /// The name and the face of each known bot.
    pub(crate) fn faces(&self) -> Vec<(SharedString, BotFace)> {
        let bots = self.known().filter_map(|(_, bot)| bot);
        bots.map(|bot| (bot.name.clone().into(), bot.face))
            .collect()
    }

    /// That bot on Discord, if it is there.
    pub(crate) fn discord(&self, machine: &MachineId) -> Option<&BotDiscord> {
        self.bot(machine)?.discord.as_ref()
    }

    pub(crate) fn channel(&self, machine: &MachineId, id: &str) -> Option<&BotChannel> {
        let mut channels = self.discord(machine)?.channels.iter();
        channels.find(|channel| channel.id == id)
    }

    /// What tells `asker` from every account in the channels of `machine`'s
    /// bot: its name, with its id where another has that name too, or the
    /// bot isn't known.
    pub(crate) fn called(&self, machine: &MachineId, asker: &WorkAsker) -> String {
        let WorkAsker { id, name, .. } = asker;
        let is_only = self.bot(machine).is_some_and(|bot| {
            let channels = bot.discord.iter().flat_map(|discord| &discord.channels);
            let mut accounts = channels.flat_map(|channel| &channel.accounts);
            !accounts.any(|account| account.name == *name && account.id != *id)
        });
        if is_only {
            name.clone()
        } else {
            format!("{name} ({id})")
        }
    }

    /// Whether `session`, which answered in a channel, no longer does:
    /// another took its place, the channel or the bot was removed, or its Rho
    /// keeps no bot. Not while that isn't known.
    pub(crate) fn is_over(&self, session: &SessionKey) -> bool {
        match self.listing(&session.machine) {
            Some(Listing::Read(_) | Listing::TooOld) => {}
            Some(Listing::Reading | Listing::Failed(_)) | None => return false,
        }
        let discord = self.discord(&session.machine);
        let mut channels = discord.iter().flat_map(|discord| &discord.channels);
        !channels.any(|channel| {
            let now = channel.session.as_ref();
            now.is_some_and(|now| now.as_str() == session.id.as_str())
        })
    }

    /// The daemon of `machine`, while it is connected.
    pub(crate) fn daemon(&self, machine: &MachineId) -> Option<Daemon> {
        self.entry(machine).map(|entry| entry.daemon.clone())
    }

    /// The level asked for `account` in `channel`, until its answer comes.
    pub(crate) fn asked_level(
        &self,
        machine: &MachineId,
        channel: &str,
        account: &str,
    ) -> Option<BotLevel> {
        self.asked_of(machine, channel)
            .find_map(|asked| match asked {
                BotChannelChange::Level { account: of, level } if of == account => Some(*level),
                _ => None,
            })
    }

    /// The channels being added, by machine and id.
    pub(crate) fn channels_adding(&self) -> impl Iterator<Item = (MachineId, String)> + '_ {
        self.machines.iter().flat_map(|entry| {
            let adding = (entry.asked.iter()).filter(|(_, asked)| *asked == BotChannelChange::Add);
            adding.map(|(channel, _)| (entry.id.clone(), channel.clone()))
        })
    }

    fn asked_of<'a>(
        &'a self,
        machine: &MachineId,
        channel: &'a str,
    ) -> impl Iterator<Item = &'a BotChannelChange> {
        let asked = self.entry(machine).map_or(&[][..], |entry| &entry.asked);
        let of_channel = asked.iter().filter(move |(of, _)| of == channel);
        of_channel.map(|(_, change)| change)
    }

    /// `machine` connected to `daemon`: follows its bot.
    pub(crate) fn connected(
        &mut self,
        machine: &MachineId,
        daemon: Daemon,
        cx: &mut Context<'_, Self>,
    ) {
        self.forget(machine, cx);
        let keeps = daemon.info().keeps_bot();
        self.machines.push(MachineBot {
            id: machine.clone(),
            daemon: daemon.clone(),
            listing: if keeps {
                Listing::Reading
            } else {
                Listing::TooOld
            },
            asked: Vec::new(),
        });
        if keeps {
            let machine = machine.clone();
            cx.spawn(async move |this, cx| {
                let read = daemon.bot().await;
                let _ = this.update(cx, |this, cx| this.read(&machine, &daemon, read, cx));
            })
            .detach();
        }
    }

    /// `daemon` answered with `machine`'s bot, unless a change, which is
    /// newer, came first.
    fn read(
        &mut self,
        machine: &MachineId,
        daemon: &Daemon,
        read: Result<Option<Bot>, DaemonError>,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(entry) = self.entry_mut(machine) else {
            return;
        };
        if !entry.daemon.is_same_connection(daemon) || !matches!(entry.listing, Listing::Reading) {
            return;
        }
        entry.listing = match read {
            Ok(bot) => Listing::Read(bot),
            Err(error) => Listing::Failed(error.to_string().into()),
        };
        cx.notify();
    }

    /// `machine`'s daemon pushed its bot.
    pub(crate) fn changed(
        &mut self,
        machine: &MachineId,
        bot: Option<Bot>,
        cx: &mut Context<'_, Self>,
    ) {
        if let Some(entry) = self.entry_mut(machine) {
            entry.listing = Listing::Read(bot);
            cx.notify();
        }
    }

    /// `machine`'s connection is gone.
    pub(crate) fn forget(&mut self, machine: &MachineId, cx: &mut Context<'_, Self>) {
        self.machines.retain(|entry| entry.id != *machine);
        cx.notify();
    }

    /// Asks for `change` of `channel`, unless just that is on its way. What
    /// it changes comes with the bot; a refusal is told as `failed`.
    pub(crate) fn change(
        &mut self,
        machine: &MachineId,
        channel: &str,
        change: BotChannelChange,
        failed: impl Into<SharedString>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if self
            .asked_of(machine, channel)
            .any(|asked| *asked == change)
        {
            return;
        }
        let failed = failed.into();
        let Some(entry) = self.entry_mut(machine) else {
            // It went while a menu or a question was open.
            failure::tell(failed, pull_requests::not_connected(machine), window, cx);
            return;
        };
        entry.asked.push((channel.to_owned(), change.clone()));
        let daemon = entry.daemon.clone();
        let (machine, channel) = (machine.clone(), channel.to_owned());
        cx.spawn_in(window, async move |this, cx| {
            let answer = daemon.change_bot_channel(&channel, change.clone()).await;
            let _ = this.update_in(cx, |this, window, cx| {
                if let Some(entry) = this.entry_mut(&machine) {
                    if entry.daemon.is_same_connection(&daemon) {
                        entry
                            .asked
                            .retain(|(of, asked)| *of != channel || *asked != change);
                    }
                }
                if let Err(error) = answer {
                    failure::tell(failed, error.to_string(), window, cx);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Removes `machine`'s bot, telling if that fails.
    pub(crate) fn remove(
        &self,
        machine: &MachineId,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let failed = "Couldn't remove the bot";
        let Some(daemon) = self.daemon(machine) else {
            failure::tell(failed, pull_requests::not_connected(machine), window, cx);
            return;
        };
        cx.spawn_in(window, async move |_, cx| {
            if let Err(error) = daemon.remove_bot().await {
                let _ = cx.update(|window, cx| {
                    failure::tell(failed, error.to_string(), window, cx);
                });
            }
        })
        .detach();
    }
}
