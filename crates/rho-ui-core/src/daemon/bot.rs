//! The bot people can @ in a Discord channel (`rho/bot/*`), which the
//! daemon signs in as: one on a machine, with the channels it answers in
//! and what each account may do in them. Its names are other people's text.

use std::path::PathBuf;

use rho_protocol::{
    methods, Bot, BotAccount, BotAddParams, BotChannelCanReadParams, BotChannelLevelParams,
    BotChannelParams, BotChannelsParams, BotDiscordAddParams, BotFace, BotGetParams, BotLevel,
    BotOpenParams, BotRemoveParams, BotSetParams, BotVisibleChannel, DaemonFeature, SecretValue,
};

use super::{Daemon, DaemonError, DaemonInfo, SessionId};

impl DaemonInfo {
    /// Whether it can sign in as a bot (`bot`).
    pub fn keeps_bot(&self) -> bool {
        self.features.contains(&DaemonFeature::Bot)
    }
}

/// One change to a channel the bot answers in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BotChannelChange {
    /// Have the bot answer in it, at first only its owner.
    Add,
    /// Have it no longer do so. The channel's folder stays.
    Remove,
    /// Set what an account, by its id, may do there; [`BotLevel::None`]
    /// takes it off the list.
    Level {
        /// The account's id: two may share a name.
        account: String,
        /// Its level from now on.
        level: BotLevel,
    },
    /// Whether the bot may read a folder for the channel.
    CanRead {
        /// The folder.
        path: PathBuf,
        /// Whether it may from now on.
        allowed: bool,
    },
}

impl Daemon {
    /// The machine's bot, if it has one. From then on each change arrives
    /// as [`super::DaemonEvent::BotChanged`], which may overtake this
    /// answer on its way to the caller: it is the newer one.
    ///
    /// # Errors
    ///
    /// Fails if the daemon rejects the request, as one whose
    /// [`DaemonInfo::keeps_bot`] is false, or the connection is gone.
    pub async fn bot(&self) -> Result<Option<Bot>, DaemonError> {
        let state = self
            .client
            .request::<methods::BotGet>(&BotGetParams::default())
            .await?;
        Ok(state.bot)
    }

    /// Gives the machine a bot of this name and face, which lives in Rho
    /// alone.
    ///
    /// # Errors
    ///
    /// Fails if the machine has one, or the connection is gone.
    pub async fn add_bot(&self, name: String, face: BotFace) -> Result<(), DaemonError> {
        self.client
            .request::<methods::BotAdd>(&BotAddParams::new(name, face))
            .await?;
        Ok(())
    }

    /// Names the machine's bot anew in Rho.
    ///
    /// # Errors
    ///
    /// Fails if it has none, or the connection is gone.
    pub async fn rename_bot(&self, name: String) -> Result<(), DaemonError> {
        self.client
            .request::<methods::BotSet>(&BotSetParams::new(Some(name), None))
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
        self.client
            .request::<methods::BotDiscordAdd>(&BotDiscordAddParams::new(token))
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
            .client
            .request::<methods::BotOpen>(&BotOpenParams::default())
            .await?;
        Ok((opened.session.into(), opened.folder))
    }

    /// Removes the machine's bot, with its token and channels.
    ///
    /// # Errors
    ///
    /// Fails if there is none, or the connection is gone.
    pub async fn remove_bot(&self) -> Result<(), DaemonError> {
        self.client
            .request::<methods::BotRemove>(&BotRemoveParams::default())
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
            .client
            .request::<methods::BotChannels>(&BotChannelsParams::default())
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
            .client
            .request::<methods::BotChannelWriters>(&BotChannelParams::new(channel))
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
            .client
            .request::<methods::BotChannelOpen>(&BotChannelParams::new(channel))
            .await?;
        Ok(answer.session.into())
    }

    /// Makes `change` to `channel`, by its id.
    ///
    /// # Errors
    ///
    /// Fails if the bot can't see the channel or doesn't answer there, the
    /// daemon refuses the change, as of the owner's level or a folder of
    /// Rho's own, or the connection is gone.
    pub async fn change_bot_channel(
        &self,
        channel: &str,
        change: BotChannelChange,
    ) -> Result<(), DaemonError> {
        let client = &self.client;
        match change {
            BotChannelChange::Add => {
                let params = BotChannelParams::new(channel);
                client.request::<methods::BotChannelAdd>(&params).await?
            }
            BotChannelChange::Remove => {
                let params = BotChannelParams::new(channel);
                client.request::<methods::BotChannelRemove>(&params).await?
            }
            BotChannelChange::Level { account, level } => {
                let params = BotChannelLevelParams::new(channel, account, level);
                client
                    .request::<methods::BotChannelSetLevel>(&params)
                    .await?
            }
            BotChannelChange::CanRead { path, allowed } => {
                let params = BotChannelCanReadParams::new(channel, path, allowed);
                client
                    .request::<methods::BotChannelCanRead>(&params)
                    .await?
            }
        };
        Ok(())
    }
}
