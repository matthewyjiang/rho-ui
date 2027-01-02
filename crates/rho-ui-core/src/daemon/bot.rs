//! The bot people can @ in a Discord channel (`rho/bot/*`), which the
//! daemon signs in as: each with the channels it answers in
//! and what each account may do in them. Its names are other people's text.

use std::path::PathBuf;

use rho_protocol::{
    methods, BotAccount, BotAddParams, BotChannelCanReadParams, BotChannelDefaultModeParams,
    BotChannelLeadParams, BotChannelLevelParams, BotChannelParams, BotChannelShellAccessParams,
    BotChannelWebAccessParams, BotChannelWorkApprovalParams, BotChannelsParams,
    BotDiscordAddParams, BotDiscordRemoveParams, BotGetParams, BotId, BotLevel, BotOpenParams,
    BotPart, BotRemoval, BotRemovalParams, BotRemoveParams, BotSetParams, BotState,
    BotVisibleChannel, DaemonId, Place, SecretValue,
};

use super::{Daemon, DaemonError, SessionId};
use crate::PermissionMode;
use rho_protocol::methods::{BotLook, BotPicture};

/// What to do with the PNG when changing a look.
#[derive(Debug)]
pub enum DiscordPicture {
    /// Keep it for a later sign-in, leaving the Discord account alone.
    Save(BotPicture),
    /// Also replace the picture on the Discord account.
    Replace(BotPicture),
}

/// One change to a channel the bot answers in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BotChannelChange {
    /// Have the bot answer in it, at first only its owner.
    Add,
    /// Have it no longer do so, and delete what Rho holds of the channel.
    Remove,
    /// Set what an account, by its id, may do there; [`BotLevel::None`]
    /// takes it off the list.
    Level {
        /// The account's id: two may share a name.
        account: String,
        /// Its level from now on.
        level: BotLevel,
    },
    /// Whether starting work needs the owner's approval.
    WorkApproval {
        /// The preference and link shown when the owner clicked.
        revision: String,
        /// Ask before starting a session or messaging the designated lead.
        required: bool,
    },
    /// Whether what the private chat posts there needs the owner's approval.
    PostApproval {
        /// The preference and link shown when the owner clicked.
        revision: String,
        /// Ask before each post.
        required: bool,
    },
    /// Whether the bot may search the web and read public pages there.
    WebAccess(bool),
    /// Whether the bot may run commands there, in a sandbox. Allowing it is
    /// refused where Rho's machine can't run one, with the reason.
    ShellAccess(bool),
    /// Set the mode new work from it runs in, any but Plan.
    DefaultMode(PermissionMode),
    /// Have the bot hand work to this session, a lead of its own machine, or
    /// to none. It cancels the requests that wait for the lead before.
    Lead(Option<SessionId>),
    /// Whether the bot may read a folder for the channel.
    CanRead {
        /// The linked machine the folder is on, unless it is the bot's own.
        machine: Option<DaemonId>,
        /// The folder, as that machine writes it.
        path: PathBuf,
        /// Whether it may from now on.
        allowed: bool,
    },
}

impl Daemon {
    /// The machine's bot, if it has one, and why something of it isn't
    /// deleted yet. From then on each change arrives as
    /// [`super::DaemonEvent::BotChanged`], which may overtake this answer on
    /// its way to the caller: it is the newer one.
    ///
    /// # Errors
    ///
    /// Fails if the daemon rejects the request or the connection is gone.
    pub async fn bot(&self) -> Result<BotState, DaemonError> {
        Ok(self
            .client
            .request::<methods::BotGet>(&BotGetParams::default())
            .await?)
    }

    /// Adds a bot in Rho alone.
    ///
    /// # Errors
    ///
    /// Fails if the daemon refuses the bot or disconnects.
    pub async fn add_bot(
        &self,
        name: String,
        look: BotLook,
        picture: Option<BotPicture>,
    ) -> Result<(), DaemonError> {
        let mut params = BotAddParams::new(name, look.face());
        params.look = Some(look);
        params.picture = picture;
        self.client
            .request::<methods::BotAdd>(&params.additional())
            .await?;
        Ok(())
    }

    /// Binds requests for the bot `id` to this connection.
    pub fn bot_client(&self, id: BotId) -> BotClient {
        BotClient {
            daemon: self.clone(),
            id,
        }
    }
}

/// A single bot on one connection.
#[derive(Clone, Debug)]
pub struct BotClient {
    daemon: Daemon,
    id: BotId,
}

impl BotClient {
    /// Whether a reply still belongs to the current connection.
    pub fn is_current(&self, daemon: &Daemon) -> bool {
        self.daemon.is_same_connection(daemon)
    }

    /// Changes the name, look or both in one request. Omitted fields stay as they are.
    ///
    /// # Errors
    ///
    /// Fails if the daemon refuses the edit or disconnects.
    pub async fn edit(
        &self,
        name: Option<String>,
        look: Option<BotLook>,
        picture: Option<DiscordPicture>,
    ) -> Result<(), DaemonError> {
        let on_discord = matches!(picture, Some(DiscordPicture::Replace(_)));
        let picture = picture.map(|choice| match choice {
            DiscordPicture::Save(png) | DiscordPicture::Replace(png) => png,
        });
        let mut params = BotSetParams::new(name, None);
        params.look = look;
        params.picture = picture;
        params.on_discord = on_discord;
        self.daemon
            .client
            .request::<methods::BotSet>(&params.for_bot(self.id.clone()))
            .await?;
        Ok(())
    }

    /// Puts the bot at `place` among the bots.
    ///
    /// # Errors
    ///
    /// Fails if the daemon refuses the place or has no such bot, or the
    /// connection is gone.
    pub async fn place_bot(&self, place: Place) -> Result<(), DaemonError> {
        self.daemon
            .client
            .request::<methods::BotSet>(&BotSetParams::at_place(place).for_bot(self.id.clone()))
            .await?;
        Ok(())
    }

    /// Puts the machine's bot on Discord, signed in with `token` once Discord
    /// took it. A new token of its app replaces the one it has.
    ///
    /// # Errors
    ///
    /// Fails if Discord refuses the token or can't be reached, it is another
    /// app's than the machine's, or the connection is gone.
    pub async fn add_bot_to_discord(&self, token: SecretValue) -> Result<(), DaemonError> {
        self.daemon
            .client
            .request::<methods::BotDiscordAdd>(
                &BotDiscordAddParams::new(token).for_bot(self.id.clone()),
            )
            .await?;
        Ok(())
    }

    /// Takes the bot off Discord, and deletes its token and what Rho holds of
    /// its channels. The bot stays, with its private chat and memory.
    ///
    /// # Errors
    ///
    /// Fails if it isn't on Discord, or the connection is gone.
    pub async fn remove_bot_from_discord(&self) -> Result<(), DaemonError> {
        let params = BotDiscordRemoveParams::default().for_bot(self.id.clone());
        self.daemon
            .client
            .request::<methods::BotDiscordRemove>(&params)
            .await?;
        Ok(())
    }

    /// The session of the bot's private chat, which the daemon starts if
    /// there is none yet, and the folder it works in.
    ///
    /// # Errors
    ///
    /// Fails if the machine has no bot, or the connection is gone.
    pub async fn open_bot(&self) -> Result<(SessionId, PathBuf), DaemonError> {
        let opened = self
            .daemon
            .client
            .request::<methods::BotOpen>(&BotOpenParams::default().for_bot(self.id.clone()))
            .await?;
        Ok((opened.session.into(), opened.folder))
    }

    /// What deleting `part` of the bot would delete: all of it by
    /// [`Self::remove_bot`], what it has on Discord by
    /// [`Self::remove_bot_from_discord`], or a channel's by
    /// [`BotChannelChange::Remove`].
    ///
    /// # Errors
    ///
    /// Fails if there is no bot, or the connection is gone.
    pub async fn bot_removal(&self, part: BotPart) -> Result<BotRemoval, DaemonError> {
        let params = BotRemovalParams::new(part).for_bot(self.id.clone());
        Ok(self
            .daemon
            .client
            .request::<methods::BotRemovalRead>(&params)
            .await?)
    }

    /// Deletes the machine's bot and everything Rho holds of it. Sessions it
    /// started stay.
    ///
    /// # Errors
    ///
    /// Fails if there is none, or the connection is gone.
    pub async fn remove_bot(&self) -> Result<(), DaemonError> {
        self.daemon
            .client
            .request::<methods::BotRemove>(&BotRemoveParams::default().for_bot(self.id.clone()))
            .await?;
        Ok(())
    }

    /// The channels the bot can see on its servers, those it answers in
    /// too.
    ///
    /// # Errors
    ///
    /// Fails if there is no bot, Discord can't be reached, or the connection
    /// is gone.
    pub async fn bot_channels(&self) -> Result<Vec<BotVisibleChannel>, DaemonError> {
        let answer = self
            .daemon
            .client
            .request::<methods::BotChannels>(&BotChannelsParams::default().for_bot(self.id.clone()))
            .await?;
        Ok(answer.channels)
    }

    /// Who wrote in `channel`, one the bot answers in, of late, with
    /// everyone who has a level there.
    ///
    /// # Errors
    ///
    /// Fails if the bot doesn't answer there, Discord can't be reached, or
    /// the connection is gone.
    pub async fn bot_channel_writers(&self, channel: &str) -> Result<Vec<BotAccount>, DaemonError> {
        let answer = self
            .daemon
            .client
            .request::<methods::BotChannelWriters>(
                &BotChannelParams::new(channel).for_bot(self.id.clone()),
            )
            .await?;
        Ok(answer.accounts)
    }

    /// The session that answers in `channel`, started if there is none yet.
    ///
    /// # Errors
    ///
    /// Fails if the bot doesn't answer there, the session can't start, or
    /// the connection is gone.
    pub async fn open_bot_channel(&self, channel: &str) -> Result<SessionId, DaemonError> {
        let answer = self
            .daemon
            .client
            .request::<methods::BotChannelOpen>(
                &BotChannelParams::new(channel).for_bot(self.id.clone()),
            )
            .await?;
        Ok(answer.session.into())
    }

    /// The lead that gets the work of `channel`, if one is designated.
    ///
    /// # Errors
    ///
    /// Fails if the bot doesn't answer there, or the connection
    /// is gone.
    pub async fn bot_channel_lead(&self, channel: &str) -> Result<Option<SessionId>, DaemonError> {
        let params = BotChannelLeadParams::Status {
            bot_id: self.id.clone(),
            channel: channel.to_owned(),
        };
        let client = &self.daemon.client;
        let answer = client.request::<methods::BotChannelLead>(&params).await?;
        Ok(answer.session.map(Into::into))
    }

    /// Makes `change` to `channel`, by its id.
    ///
    /// # Errors
    ///
    /// Fails if the bot can't see the channel or doesn't answer there, the
    /// daemon refuses the change, as of the owner's level, a folder of
    /// Rho's own or a busy lead, or the connection is gone.
    pub async fn change_bot_channel(
        &self,
        channel: &str,
        change: BotChannelChange,
    ) -> Result<(), DaemonError> {
        let client = &self.daemon.client;
        match change {
            BotChannelChange::Add => {
                let params = BotChannelParams::new(channel).for_bot(self.id.clone());
                client.request::<methods::BotChannelAdd>(&params).await?
            }
            BotChannelChange::Remove => {
                let params = BotChannelParams::new(channel).for_bot(self.id.clone());
                client.request::<methods::BotChannelRemove>(&params).await?
            }
            BotChannelChange::Level { account, level } => {
                let params =
                    BotChannelLevelParams::new(channel, account, level).for_bot(self.id.clone());
                client
                    .request::<methods::BotChannelSetLevel>(&params)
                    .await?
            }
            BotChannelChange::WorkApproval { revision, required } => {
                let (bot, channel) = (self.id.clone(), channel.to_owned());
                let params = BotChannelWorkApprovalParams::new(bot, channel, revision, required);
                client
                    .request::<methods::BotChannelSetWorkApproval>(&params)
                    .await?
            }
            BotChannelChange::PostApproval { revision, required } => {
                let (bot, channel) = (self.id.clone(), channel.to_owned());
                let params = BotChannelWorkApprovalParams::new(bot, channel, revision, required);
                client
                    .request::<methods::BotChannelSetPostApproval>(&params)
                    .await?
            }
            BotChannelChange::WebAccess(allowed) => {
                let params = BotChannelWebAccessParams::new(self.id.clone(), channel, allowed);
                client
                    .request::<methods::BotChannelSetWebAccess>(&params)
                    .await?
            }
            BotChannelChange::ShellAccess(allowed) => {
                let mut params = BotChannelShellAccessParams::new(self.id.clone(), channel);
                params.allowed = Some(allowed);
                client
                    .request::<methods::BotChannelSetShellAccess>(&params)
                    .await?;
                return Ok(());
            }
            BotChannelChange::DefaultMode(mode) => {
                let params = BotChannelDefaultModeParams::new(
                    self.id.clone(),
                    channel.to_owned(),
                    mode.to_wire(),
                );
                client
                    .request::<methods::BotChannelSetDefaultMode>(&params)
                    .await?
            }
            BotChannelChange::Lead(session) => {
                let (bot_id, channel) = (self.id.clone(), channel.to_owned());
                let params = match session {
                    Some(session) => BotChannelLeadParams::Set {
                        bot_id,
                        channel,
                        session: session.to_wire(),
                    },
                    None => BotChannelLeadParams::Remove { bot_id, channel },
                };
                client.request::<methods::BotChannelLead>(&params).await?;
                return Ok(());
            }
            BotChannelChange::CanRead {
                machine,
                path,
                allowed,
            } => {
                let params =
                    BotChannelCanReadParams::new(channel, path, allowed).for_bot(self.id.clone());
                let params = match machine {
                    Some(machine) => params.on(machine),
                    None => params,
                };
                client
                    .request::<methods::BotChannelCanRead>(&params)
                    .await?
            }
        };
        Ok(())
    }
}
