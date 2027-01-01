//! Per-machine bot state and UniFFI records wrapping `rho-ui-core`'s bot
//! daemon API (`rho/bot/*`).

use std::{
    collections::{BTreeMap, HashSet},
    path::PathBuf,
};

use rho_ui_core::{
    Bot, BotAccount, BotChannel, BotChannelChange, BotClient, BotConnection, BotDiscord, BotFolder,
    BotId, BotPart, BotRemoval, BotState, BotVisibleChannel, DaemonError, DaemonId, DaemonInfo,
    MachineId, SecretValue,
};

use crate::{client::Client, event::ClientError};

/// Optional custom portrait from the bot roster. IDs may be newer than the renderer.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct BotLook {
    /// Shape ID.
    pub shape: String,
    /// Material ID.
    pub material: String,
    /// Body colour in #rrggbb.
    pub body: String,
    /// Eye colour in #rrggbb.
    pub eyes: String,
    /// Extrusion in model units.
    pub depth: u8,
}

impl BotLook {
    pub(crate) fn of(bot: &Bot) -> Option<Self> {
        let look = bot.look.as_ref()?;
        Some(Self {
            shape: look.shape.as_str().to_owned(),
            material: look.material.as_str().to_owned(),
            body: look.body.as_str().to_owned(),
            eyes: look.eyes.as_str().to_owned(),
            depth: look.depth.get(),
        })
    }
}

/// Which face a machine's bot wears.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum BotFace {
    /// Speech bubble.
    #[default]
    Chat,
    /// Cat.
    Cat,
    /// Bunny.
    Bunny,
    /// Cloud.
    Cloud,
    /// Shield.
    Shield,
    /// Sprout.
    Sprout,
}

impl From<rho_ui_core::BotFace> for BotFace {
    fn from(face: rho_ui_core::BotFace) -> Self {
        match face {
            rho_ui_core::BotFace::Cat => Self::Cat,
            rho_ui_core::BotFace::Bunny => Self::Bunny,
            rho_ui_core::BotFace::Cloud => Self::Cloud,
            rho_ui_core::BotFace::Shield => Self::Shield,
            rho_ui_core::BotFace::Sprout => Self::Sprout,
            _ => Self::Chat,
        }
    }
}

impl From<BotFace> for rho_ui_core::BotFace {
    fn from(face: BotFace) -> Self {
        match face {
            BotFace::Chat => Self::Chat,
            BotFace::Cat => Self::Cat,
            BotFace::Bunny => Self::Bunny,
            BotFace::Cloud => Self::Cloud,
            BotFace::Shield => Self::Shield,
            BotFace::Sprout => Self::Sprout,
        }
    }
}

/// What a Discord account may do in a channel the bot answers in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum BotLevel {
    /// Ignored.
    #[default]
    None,
    /// Gets answers.
    Ask,
    /// Gets answers, and starts work the person approves.
    Work,
}

impl From<rho_ui_core::BotLevel> for BotLevel {
    fn from(level: rho_ui_core::BotLevel) -> Self {
        match level {
            rho_ui_core::BotLevel::Ask => Self::Ask,
            rho_ui_core::BotLevel::Work => Self::Work,
            _ => Self::None,
        }
    }
}

impl From<BotLevel> for rho_ui_core::BotLevel {
    fn from(level: BotLevel) -> Self {
        match level {
            BotLevel::None => Self::None,
            BotLevel::Ask => Self::Ask,
            BotLevel::Work => Self::Work,
        }
    }
}

/// How a bot's Discord connection stands.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum BotConnectionState {
    /// Signing in to Discord.
    Connecting,
    /// Connected to Discord.
    Connected,
    /// Discord is unreachable.
    Offline {
        /// Why, in rho's words.
        reason: String,
    },
    /// Discord refused the bot's token or app.
    Refused {
        /// Why, in rho's words.
        reason: String,
    },
    /// A state a newer daemon sends.
    Unknown,
}

impl From<&BotConnection> for BotConnectionState {
    fn from(connection: &BotConnection) -> Self {
        match connection {
            BotConnection::Connecting => Self::Connecting,
            BotConnection::Connected => Self::Connected,
            BotConnection::Offline { message } => Self::Offline {
                reason: message.clone(),
            },
            BotConnection::Refused { message } => Self::Refused {
                reason: message.clone(),
            },
            _ => Self::Unknown,
        }
    }
}

/// One Discord account with a level in a bot channel (or who recently wrote
/// there).
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct BotAccountSummary {
    /// Discord account id (unique even when two share a name).
    pub id: String,
    /// Account display name (other people's text: draw as one line, never Markdown).
    pub name: String,
    /// Access level in this channel.
    pub level: BotLevel,
    /// Whether this account is the bot's owner.
    pub owner: bool,
    /// Whether this account is a Discord bot.
    pub bot: bool,
}

impl From<&BotAccount> for BotAccountSummary {
    fn from(account: &BotAccount) -> Self {
        Self {
            id: account.id.clone(),
            name: account.name.clone(),
            level: account.level.into(),
            owner: account.owner,
            bot: account.bot,
        }
    }
}

/// A folder a bot may read for a Discord channel.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct BotFolderSummary {
    /// Linked machine's daemon id, or `None` when on the bot's own machine.
    pub machine: Option<String>,
    /// Linked machine's own name, when `machine` is `Some`.
    pub machine_name: Option<String>,
    /// Folder path, as its machine writes it.
    pub path: String,
    /// Lead name when the folder is a lead's.
    pub lead: Option<String>,
}

impl From<&BotFolder> for BotFolderSummary {
    fn from(folder: &BotFolder) -> Self {
        Self {
            machine: folder.machine.as_ref().map(|id| id.id.as_str().to_owned()),
            machine_name: folder.machine.as_ref().map(|id| id.name.clone()),
            path: folder.path.to_string_lossy().into_owned(),
            lead: folder.lead.clone(),
        }
    }
}

/// One Discord channel the bot answers in.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct BotChannelSummary {
    /// Discord channel id.
    pub id: String,
    /// Channel name without `#` (other people's text: one line, never Markdown).
    pub name: String,
    /// Discord server id.
    pub server_id: String,
    /// Discord server name.
    pub server_name: String,
    /// Session currently answering in this channel, if one has started.
    pub session: Option<String>,
    /// True when the channel has no active answering session.
    pub over: bool,
    /// True when Discord reports the channel deleted or invisible to the bot.
    pub missing: bool,
    /// Permission the bot lacks in this channel, if any.
    pub lacks: Option<String>,
    /// Accounts with access levels in this channel.
    pub accounts: Vec<BotAccountSummary>,
    /// Folders the bot may read for this channel.
    pub folders: Vec<BotFolderSummary>,
}

impl From<&BotChannel> for BotChannelSummary {
    fn from(channel: &BotChannel) -> Self {
        let session = channel.session.as_ref().map(|id| id.as_str().to_owned());
        Self {
            id: channel.id.clone(),
            name: channel.name.clone(),
            server_id: channel.server.id.clone(),
            server_name: channel.server.name.clone(),
            over: session.is_none(),
            session,
            missing: channel.missing,
            lacks: channel.lacks.clone(),
            accounts: channel
                .accounts
                .iter()
                .map(BotAccountSummary::from)
                .collect(),
            folders: channel
                .can_read
                .iter()
                .map(BotFolderSummary::from)
                .collect(),
        }
    }
}

/// A bot's Discord configuration and channels.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct BotDiscordSummary {
    /// Discord application id.
    pub app_id: String,
    /// Owner's Discord name.
    pub owner_name: String,
    /// Invite URL to add the bot to a server.
    pub invite_url: String,
    /// Current Discord connection state.
    pub connection: BotConnectionState,
    /// Number of servers the bot has joined.
    pub server_count: u32,
    /// Channels the bot answers in.
    pub channels: Vec<BotChannelSummary>,
}

impl From<&BotDiscord> for BotDiscordSummary {
    fn from(discord: &BotDiscord) -> Self {
        Self {
            app_id: discord.application.clone(),
            owner_name: discord.owner.clone(),
            invite_url: discord.invite.clone(),
            connection: BotConnectionState::from(&discord.connection),
            server_count: u32::try_from(discord.servers.len()).unwrap_or(u32::MAX),
            channels: discord
                .channels
                .iter()
                .map(BotChannelSummary::from)
                .collect(),
        }
    }
}

/// Summary of a machine's bot.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct BotSummary {
    /// Bot display name (other people's text: one line, never Markdown).
    pub name: String,
    /// Selected face.
    pub face: BotFace,
    /// Session id of the bot's private chat, once opened.
    pub chat_session: Option<String>,
    /// Discord connection and channels, if put on Discord.
    pub discord: Option<BotDiscordSummary>,
    /// Why something removed of this bot isn't deleted yet, if a removal waits.
    pub removal_waits: Option<String>,
}

impl BotSummary {
    fn from_bot(bot: &Bot, removal_waits: Option<&str>) -> Self {
        Self {
            name: bot.name.clone(),
            face: bot.face.into(),
            chat_session: bot.chat.as_ref().map(|id| id.as_str().to_owned()),
            discord: bot.discord.as_ref().map(BotDiscordSummary::from),
            removal_waits: removal_waits.map(str::to_owned),
        }
    }
}

/// Per-machine bot listing state.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum BotListing {
    /// Asked the daemon, awaiting answer.
    Reading,
    /// The daemon doesn't support bots (`DaemonInfo::keeps_bot` is false).
    TooOld,
    /// Reading the bot failed.
    Failed {
        /// Why, in rho's words.
        why: String,
    },
    /// The machine has no bot.
    Absent {
        /// Why a prior removal is still waiting; while `Some`, adding is disabled.
        removal_waits: Option<String>,
    },
    /// The machine has a bot.
    Present {
        /// The bot summary.
        bot: BotSummary,
    },
}

/// One connected machine's bot entry, for the Bot screen and session list.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct MachineBotEntry {
    /// The machine id as the app named it in [`crate::Machine::id`].
    pub machine: String,
    /// Whether this machine's bot can read folders of linked machines.
    pub shares_folders: bool,
    /// The machine's daemon id, when known.
    pub daemon_id: Option<String>,
    /// What is known of its bot.
    pub listing: BotListing,
    /// Selector on a daemon that supports multiple bots.
    pub id: Option<String>,
}

/// A Discord channel visible to the bot when picking one to add.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct BotVisibleChannelSummary {
    /// Discord channel id.
    pub id: String,
    /// Channel name without `#`.
    pub name: String,
    /// Server id.
    pub server_id: String,
    /// Server name.
    pub server_name: String,
}

impl From<BotVisibleChannel> for BotVisibleChannelSummary {
    fn from(channel: BotVisibleChannel) -> Self {
        Self {
            id: channel.id,
            name: channel.name,
            server_id: channel.server.id,
            server_name: channel.server.name,
        }
    }
}

/// Which part of a bot a removal preview asks about.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum BotPartKind {
    /// The whole bot.
    Whole,
    /// One Discord channel, by id.
    Channel {
        /// Discord channel id.
        id: String,
    },
}

impl From<BotPartKind> for BotPart {
    fn from(part: BotPartKind) -> Self {
        match part {
            BotPartKind::Whole => Self::Whole,
            BotPartKind::Channel { id } => Self::Channel { channel: id },
        }
    }
}

/// What deleting a bot or channel would delete, as the daemon previews it.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct BotRemovalSummary {
    /// Whether the private chat would be deleted.
    pub chat: bool,
    /// Number of channel conversations that would be deleted.
    pub channel_conversations: u64,
    /// Whether the bot's memory would be deleted.
    pub memory: bool,
    /// Whether the Discord token would be deleted.
    pub token: bool,
    /// Sample filenames in the bot's folder.
    pub files: Vec<String>,
    /// Total count of files in the bot's folder.
    pub file_count: u64,
}

impl From<BotRemoval> for BotRemovalSummary {
    fn from(removal: BotRemoval) -> Self {
        Self {
            chat: removal.chat,
            channel_conversations: removal.channel_conversations,
            memory: removal.memory,
            token: removal.token,
            files: removal.files,
            file_count: removal.file_count,
        }
    }
}

/// One change to a bot's Discord channel.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum BotChannelEdit {
    /// Have the bot answer in this channel.
    Add,
    /// Stop answering in this channel and delete its data.
    Remove,
    /// Set an account's access level (`BotLevel::None` removes it).
    Level {
        /// Discord account id.
        account: String,
        /// New access level.
        level: BotLevel,
    },
    /// Allow or disallow reading a folder for this channel.
    CanRead {
        /// Linked machine's daemon id, or `None` for the bot's own machine.
        machine: Option<String>,
        /// Folder path, as that machine writes it.
        path: String,
        /// Whether reading is allowed.
        allowed: bool,
    },
}

impl TryFrom<BotChannelEdit> for BotChannelChange {
    type Error = ClientError;

    fn try_from(edit: BotChannelEdit) -> Result<Self, Self::Error> {
        Ok(match edit {
            BotChannelEdit::Add => Self::Add,
            BotChannelEdit::Remove => Self::Remove,
            BotChannelEdit::Level { account, level } => Self::Level {
                account,
                level: level.into(),
            },
            BotChannelEdit::CanRead {
                machine,
                path,
                allowed,
            } => {
                let machine = machine
                    .map(|id| {
                        DaemonId::new(id).map_err(|err| ClientError::InvalidAnswer {
                            message: err.to_string(),
                        })
                    })
                    .transpose()?;
                Self::CanRead {
                    machine,
                    path: PathBuf::from(path),
                    allowed,
                }
            }
        })
    }
}

/// Per-machine bot state kept inside `Client`.
#[derive(Debug, Default)]
pub(crate) struct Bots {
    pub(crate) machines: BTreeMap<String, MachineBotState>,
}

#[derive(Debug)]
pub(crate) struct MachineBotState {
    pub(crate) generation: u64,
    /// How often this connection's only bot went away.
    pub(crate) removals: u64,
    shares_folders: bool,
    daemon_id: Option<DaemonId>,
    /// True once `DaemonEvent::BotChanged` arrived on this connection: an
    /// in-flight `bot()` answer that finishes later is stale and ignored.
    received_event: bool,
    pub(crate) multiple: bool,
    pub(crate) roster: Roster,
}

#[derive(Debug, PartialEq)]
pub(crate) enum Roster {
    Reading,
    TooOld,
    Failed(String),
    Known(BTreeMap<Option<BotId>, (Option<Bot>, Option<String>)>),
}

impl Bots {
    /// Records a machine connection. Returns `true` if the snapshot changed.
    pub(crate) fn connected(&mut self, machine: &str, generation: u64, info: &DaemonInfo) -> bool {
        let roster = if info.keeps_bot() {
            Roster::Reading
        } else {
            Roster::TooOld
        };
        let state = MachineBotState {
            generation,
            removals: 0,
            shares_folders: info.shares_folders(),
            daemon_id: info.identity().map(|id| id.id.clone()),
            received_event: false,
            multiple: info.multiple_bots(),
            roster,
        };
        self.machines.insert(machine.to_owned(), state);
        true
    }

    /// Takes the answer of `Daemon::bot()` unless a newer `BotChanged` event
    /// already arrived on this connection or the connection moved on.
    pub(crate) fn read(
        &mut self,
        machine: &str,
        generation: u64,
        result: Result<BotState, DaemonError>,
    ) -> bool {
        let Some(entry) = self.machines.get_mut(machine) else {
            return false;
        };
        if entry.generation != generation || entry.received_event {
            return false;
        }
        if !matches!(entry.roster, Roster::Reading) {
            return false;
        }
        match result {
            Ok(state) => apply_state(entry, state),
            Err(err) => {
                entry.roster = Roster::Failed(err.to_string());
                true
            }
        }
    }

    /// Takes a pushed `DaemonEvent::BotChanged` for `machine`.
    pub(crate) fn changed(&mut self, machine: &str, generation: u64, state: BotState) -> bool {
        let Some(entry) = self.machines.get_mut(machine) else {
            return false;
        };
        if entry.generation != generation {
            return false;
        }
        entry.received_event = true;
        apply_state(entry, state)
    }

    /// Clears `machine`'s live bot state on disconnect or removal.
    pub(crate) fn forget(&mut self, machine: &str) -> bool {
        self.machines.remove(machine).is_some()
    }

    pub(crate) fn roster_read(&self, machine: &str) -> bool {
        self.machines
            .get(machine)
            .is_some_and(|m| !matches!(m.roster, Roster::Reading))
    }

    /// Where the bot speaks, and the channels it can post to.
    pub(crate) fn seat(&self, machine: &str, session: &str) -> Option<crate::bot_chat::Seat> {
        use crate::bot_chat::Seat;
        let Roster::Known(roster) = &self.machines.get(machine)?.roster else {
            return None;
        };
        roster.values().find_map(|(bot, _)| {
            let bot = bot.as_ref()?;
            if bot.chat.as_ref().is_some_and(|id| id.as_str() == session) {
                return Some(Seat::Private(
                    Some(crate::BotHeader {
                        name: bot.name.clone(),
                        face: bot.face.into(),
                        look: BotLook::of(bot),
                        channel: None,
                        url: None,
                    }),
                    bot.discord
                        .iter()
                        .flat_map(|discord| &discord.channels)
                        .map(|channel| (channel.id.clone(), channel.name.clone()))
                        .collect(),
                ));
            }
            let channel = bot.discord.as_ref()?.channels.iter().find(|channel| {
                channel
                    .session
                    .as_ref()
                    .is_some_and(|id| id.as_str() == session)
            })?;
            Some(Seat::Channel(Some(crate::BotHeader {
                name: bot.name.clone(),
                face: bot.face.into(),
                look: BotLook::of(bot),
                channel: Some(channel.name.clone()),
                url: rho_ui_core::discord::channel_url(channel),
            })))
        })
    }

    /// Current per-machine snapshot for Swift/Kotlin.
    pub(crate) fn snapshot(&self) -> Vec<MachineBotEntry> {
        let mut entries = Vec::new();
        for (machine, state) in &self.machines {
            let mut push = |id, listing| {
                entries.push(MachineBotEntry {
                    machine: machine.clone(),
                    id,
                    listing,
                    shares_folders: state.shares_folders,
                    daemon_id: state.daemon_id.as_ref().map(|id| id.as_str().to_owned()),
                });
            };
            match &state.roster {
                Roster::Reading => push(None, BotListing::Reading),
                Roster::TooOld => push(None, BotListing::TooOld),
                Roster::Failed(why) => push(None, BotListing::Failed { why: why.clone() }),
                Roster::Known(bots) if bots.is_empty() => push(
                    None,
                    BotListing::Absent {
                        removal_waits: None,
                    },
                ),
                Roster::Known(bots) => {
                    for (id, (bot, waits)) in bots {
                        let listing = match bot {
                            Some(bot) => BotListing::Present {
                                bot: BotSummary::from_bot(bot, waits.as_deref()),
                            },
                            None => BotListing::Absent {
                                removal_waits: waits.clone(),
                            },
                        };
                        push(id.as_ref().map(|id| id.as_str().to_owned()), listing);
                    }
                }
            }
        }
        entries
    }

    /// Machines currently awaiting their initial `bot()` answer.
    pub(crate) fn asked(&self) -> HashSet<MachineId> {
        self.machines
            .iter()
            .filter(|(_, entry)| matches!(entry.roster, Roster::Reading))
            .map(|(machine, _)| MachineId::from(machine.as_str()))
            .collect()
    }

    /// Each machine whose roster is known, including empty rosters.
    pub(crate) fn known(
        &self,
    ) -> impl Iterator<Item = (MachineId, BTreeMap<Option<BotId>, Bot>)> + '_ {
        self.machines
            .iter()
            .filter_map(|(machine, entry)| match &entry.roster {
                Roster::Known(bots) => Some((
                    MachineId::from(machine.as_str()),
                    bots.iter()
                        .filter_map(|(id, (bot, _))| Some((id.clone(), bot.clone()?)))
                        .collect(),
                )),
                Roster::TooOld => Some((MachineId::from(machine.as_str()), BTreeMap::new())),
                Roster::Reading | Roster::Failed(_) => None,
            })
    }
}

fn apply_state(entry: &mut MachineBotState, state: BotState) -> bool {
    let roster = if entry.multiple {
        state
            .bots
            .into_iter()
            .map(|item| (Some(item.id), (item.bot, item.removal_waits)))
            .collect()
    } else {
        let had = matches!(&entry.roster, Roster::Known(bots) if bots.values().any(|(bot, _)| bot.is_some()));
        if had && state.bot.is_none() {
            entry.removals += 1;
        }
        BTreeMap::from([(None, (state.bot, state.removal_waits))])
    };
    let next = Roster::Known(roster);
    let changed = entry.roster != next;
    entry.roster = next;
    changed
}

impl Client {
    // A row from a previous connection may have a different kind of selector.
    fn bot_client(&self, machine: &str, id: Option<BotId>) -> Result<BotClient, ClientError> {
        self.daemon(machine)?
            .bot_client(id)
            .ok_or_else(|| ClientError::Daemon {
                message: "The bot selection is no longer valid.".to_owned(),
            })
    }
}

#[uniffi::export]
impl Client {
    /// Current per-machine bot snapshot, for the Bot screen and session list.
    pub fn bots(&self) -> Vec<MachineBotEntry> {
        self.bots_snapshot()
    }

    /// Gives `machine` a bot of this name and face, living in Rho alone.
    ///
    /// # Errors
    ///
    /// Fails if `machine` isn't connected, already has a bot, or the daemon
    /// refuses.
    pub async fn add_bot(
        &self,
        machine: &str,
        name: String,
        face: BotFace,
    ) -> Result<(), ClientError> {
        let daemon = self.daemon(machine)?;
        daemon.add_bot(name, face.into()).await?;
        Ok(())
    }

    /// Renames `machine`'s bot in Rho.
    ///
    /// # Errors
    ///
    /// Fails if `machine` isn't connected, has no bot, or the daemon refuses.
    #[uniffi::method(default(id = None))]
    pub async fn rename_bot(
        &self,
        machine: &str,
        name: String,
        id: Option<String>,
    ) -> Result<(), ClientError> {
        let bot = self.bot_client(machine, id.map(BotId::new))?;
        bot.rename_bot(name).await?;
        Ok(())
    }

    /// Puts `machine`'s bot on Discord with `token`, or replaces its token.
    /// Never logs `token`.
    ///
    /// # Errors
    ///
    /// Fails if `machine` isn't connected, Discord refuses the token, or the
    /// daemon refuses.
    #[uniffi::method(default(id = None))]
    pub async fn add_bot_to_discord(
        &self,
        machine: &str,
        token: String,
        id: Option<String>,
    ) -> Result<(), ClientError> {
        let bot = self.bot_client(machine, id.map(BotId::new))?;
        bot.add_bot_to_discord(SecretValue::new(token)).await?;
        Ok(())
    }

    /// Opens `machine`'s bot's private chat, starting it if none exists yet,
    /// and returns its session id.
    ///
    /// # Errors
    ///
    /// Fails if `machine` isn't connected, has no bot, or the daemon refuses.
    #[uniffi::method(default(id = None))]
    pub async fn open_bot(&self, machine: &str, id: Option<String>) -> Result<String, ClientError> {
        let bot = self.bot_client(machine, id.map(BotId::new))?;
        let (session, _) = bot.open_bot().await?;
        Ok(session.as_str().to_owned())
    }

    /// Previews what deleting `part` of `machine`'s bot would remove.
    ///
    /// # Errors
    ///
    /// Fails if `machine` isn't connected, has no bot, or the daemon refuses.
    #[uniffi::method(default(id = None))]
    pub async fn bot_removal(
        &self,
        machine: &str,
        part: BotPartKind,
        id: Option<String>,
    ) -> Result<BotRemovalSummary, ClientError> {
        let bot = self.bot_client(machine, id.map(BotId::new))?;
        let removal = bot.bot_removal(part.into()).await?;
        Ok(removal.into())
    }

    /// Deletes `machine`'s bot and everything Rho holds of it.
    ///
    /// # Errors
    ///
    /// Fails if `machine` isn't connected, has no bot, or the daemon refuses.
    #[uniffi::method(default(id = None))]
    pub async fn remove_bot(&self, machine: &str, id: Option<String>) -> Result<(), ClientError> {
        let bot = self.bot_client(machine, id.map(BotId::new))?;
        bot.remove_bot().await?;
        Ok(())
    }

    /// Lists the Discord channels visible to `machine`'s bot on its servers.
    ///
    /// # Errors
    ///
    /// Fails if `machine` isn't connected, has no bot on Discord, or Discord
    /// can't be reached.
    #[uniffi::method(default(id = None))]
    pub async fn bot_channels(
        &self,
        machine: &str,
        id: Option<String>,
    ) -> Result<Vec<BotVisibleChannelSummary>, ClientError> {
        let bot = self.bot_client(machine, id.map(BotId::new))?;
        let channels = bot.bot_channels().await?;
        Ok(channels
            .into_iter()
            .map(BotVisibleChannelSummary::from)
            .collect())
    }

    /// Lists accounts who recently wrote in `channel` plus those with a level
    /// there.
    ///
    /// # Errors
    ///
    /// Fails if `machine` isn't connected, the bot doesn't answer there, or
    /// Discord can't be reached.
    #[uniffi::method(default(id = None))]
    pub async fn bot_channel_writers(
        &self,
        machine: &str,
        channel: &str,
        id: Option<String>,
    ) -> Result<Vec<BotAccountSummary>, ClientError> {
        let bot = self.bot_client(machine, id.map(BotId::new))?;
        let accounts = bot.bot_channel_writers(channel).await?;
        Ok(accounts.iter().map(BotAccountSummary::from).collect())
    }

    /// Opens the session answering in `channel`, starting it if none exists,
    /// and returns its session id.
    ///
    /// # Errors
    ///
    /// Fails if `machine` isn't connected, the bot doesn't answer there, or
    /// the daemon refuses.
    #[uniffi::method(default(id = None))]
    pub async fn open_bot_channel(
        &self,
        machine: &str,
        channel: &str,
        id: Option<String>,
    ) -> Result<String, ClientError> {
        let bot = self.bot_client(machine, id.map(BotId::new))?;
        let session = bot.open_bot_channel(channel).await?;
        Ok(session.as_str().to_owned())
    }

    /// Applies `edit` to `channel` on `machine`'s bot.
    ///
    /// # Errors
    ///
    /// Fails if `machine` isn't connected or the daemon refuses the change.
    #[uniffi::method(default(id = None))]
    pub async fn change_bot_channel(
        &self,
        machine: &str,
        channel: &str,
        edit: BotChannelEdit,
        id: Option<String>,
    ) -> Result<(), ClientError> {
        let bot = self.bot_client(machine, id.map(BotId::new))?;
        bot.change_bot_channel(channel, edit.try_into()?).await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use rho_ui_core::BotFace as WireFace;

    use super::*;

    fn reading() -> Bots {
        let mut bots = Bots::default();
        bots.machines.insert(
            "devbox".to_owned(),
            MachineBotState {
                generation: 1,
                removals: 0,
                shares_folders: true,
                daemon_id: None,
                received_event: false,
                multiple: false,
                roster: Roster::Reading,
            },
        );
        bots
    }

    #[test]
    fn a_look_change_alone_refreshes_home_and_the_open_chat() {
        use crate::{bot_chat::Seat, session_list::Sessions, ListBotKind};
        let mut bots = reading();
        let mut sessions = Sessions::default();
        let mut bot = serde_json::json!({"name":"helper","face":"cat","chat":"chat"});
        let mut update = |value| {
            let bot: Bot = serde_json::from_value(value).expect("valid bot");
            assert!(bots.changed("devbox", 1, BotState::new(Some(bot), None)));
            assert!(sessions.sync_bots(&bots));
            let list = sessions
                .rebuild(["devbox"], &HashSet::new())
                .expect("new listing");
            let Some(ListBotKind::Chat { look, .. }) = &list.rows[0].bot else {
                panic!("expected bot row")
            };
            let Some(Seat::Private(Some(header), _)) = bots.seat("devbox", "chat") else {
                panic!("expected chat")
            };
            assert_eq!(look, &header.look);
            header.look
        };
        assert_eq!(update(bot.clone()), None);
        bot["look"] = serde_json::json!({"shape":"ghost","material":"glass","depth":8,"body":"#010203","eyes":"#ffeedd"});
        assert_eq!(
            update(bot.clone()).expect("custom portrait").body,
            "#010203"
        );
        bot["look"]["depth"] = 9.into();
        assert_eq!(update(bot), None);
    }

    #[test]
    fn bot_changed_event_wins_over_late_read() {
        let mut bots = reading();
        assert_eq!(bots.asked().len(), 1);

        let pushed = Bot::new("helper", WireFace::Cat, None, None);
        assert!(bots.changed("devbox", 1, BotState::new(Some(pushed), None)));
        assert!(bots.asked().is_empty());

        // A late `bot()` response from before the push must not overwrite it.
        let stale = BotState::new(None, None);
        assert!(!bots.read("devbox", 1, Ok(stale)));

        let snap = bots.snapshot();
        assert_eq!(snap.len(), 1);
        match &snap[0].listing {
            BotListing::Present { bot } => {
                assert_eq!(bot.name, "helper");
                assert_eq!(bot.face, BotFace::Cat);
            }
            other => panic!("expected Present, got {other:?}"),
        }
    }
}
