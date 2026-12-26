//! The fake daemon's bot (`rho/bot/*`), which signs in nowhere: it takes
//! any token but [`REFUSED_BOT_TOKEN`], and sees the channels of one server
//! of its own making. A test edits the bot as Discord or another client
//! would ([`FakeDaemon::edit_bot`]).

use std::sync::Arc;

use rho_protocol::{
    Bot, BotAccount, BotAddParams, BotChangeResponse, BotChannel, BotChannelCanReadParams,
    BotChannelLevelParams, BotChannelOpenResponse, BotChannelParams, BotChannelWritersResponse,
    BotChannelsParams, BotChannelsResponse, BotConnection, BotDiscord, BotDiscordAddParams,
    BotFolder, BotGetParams, BotLevel, BotOpenParams, BotOpenResponse, BotPart, BotRemoval,
    BotRemovalParams, BotRemoveParams, BotServer, BotService, BotSetParams, BotSetResponse,
    BotState, BotVisibleChannel, BotWatch, DaemonIdentity, ErrorCode, RpcError, SessionId,
};
use tokio::sync::watch;

use super::{
    hold::{released, Answers},
    host::failed,
    service::Fake,
    FakeDaemon, FakeSession, State,
};

/// The token the fake daemon's Discord refuses.
pub const REFUSED_BOT_TOKEN: &str = "refused-token";

/// The files someone put in the bot's folder.
const BOT_FILES: [&str; 2] = ["papers.csv", "notes.md"];

/// The channels the bot can see, by id and name.
const CHANNELS: [(&str, &str); 4] = [
    ("c-agents", "agents"),
    ("c-announcements", "announcements"),
    ("c-general", "general"),
    ("c-papers", "papers"),
];

/// Whether the fake daemon keeps a bot.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BotMethods {
    /// It doesn't name the feature.
    #[default]
    Missing,
    /// It does, and has none until a client adds one or a test edits it.
    Served,
    /// As [`Self::Served`], but from before a bot could use folders of
    /// linked machines.
    Alone,
    /// It does, but can't read it: `rho/bot/get` is refused.
    Refused,
}

/// The machine's bot, and who writes in its channels.
#[derive(Debug)]
pub(super) struct FakeBot {
    pub(super) methods: BotMethods,
    state: watch::Sender<Arc<BotState>>,
    /// Why no work starts, if a test says so.
    pub(super) work_fails: Option<&'static str>,
}

impl FakeBot {
    pub(super) fn new(methods: BotMethods) -> Self {
        Self {
            methods,
            state: watch::Sender::new(Arc::new(BotState::new(None, None))),
            work_fails: None,
        }
    }

    pub(super) fn now(&self) -> Option<Bot> {
        self.state.borrow().bot.clone()
    }

    fn set(&self, bot: Option<Bot>) {
        self.state.send_modify(|state| {
            let waits = state.removal_waits.clone();
            *state = Arc::new(BotState::new(bot, waits));
        });
    }

    fn bot(&self) -> Result<Bot, RpcError> {
        self.now().ok_or_else(|| failed("There is no bot."))
    }

    /// Has `change` made to the bot on Discord.
    fn change_discord<T>(
        &self,
        change: impl FnOnce(&mut BotDiscord) -> Result<T, RpcError>,
    ) -> Result<T, RpcError> {
        let mut bot = self.bot()?;
        let discord = bot.discord.as_mut();
        let changed = change(discord.ok_or_else(|| failed("The bot isn't on Discord."))?)?;
        self.set(Some(bot));
        Ok(changed)
    }

    /// Has `change` made to `channel`, one the bot answers in.
    fn change<T>(
        &self,
        channel: &str,
        change: impl FnOnce(&mut BotChannel) -> Result<T, RpcError>,
    ) -> Result<T, RpcError> {
        self.change_discord(|discord| {
            let mut channels = discord.channels.iter_mut();
            let channel = channels.find(|added| added.id == channel);
            change(channel.ok_or_else(|| failed("The bot doesn't answer in this channel."))?)
        })
    }
}

fn server() -> BotServer {
    BotServer::new("s-lab", "Lunar Lab")
}

fn owner() -> BotAccount {
    let mut owner = BotAccount::new("u-matt", "matt", BotLevel::Work);
    owner.owner = true;
    owner
}

/// Who wrote in every channel, but the owner. Two share a name.
fn writers() -> Vec<BotAccount> {
    let mut helper = BotAccount::new("u-helper", "helper-bot", BotLevel::None);
    helper.bot = true;
    vec![
        BotAccount::new("u-alex", "alex", BotLevel::None),
        BotAccount::new("u-alex-2", "alex", BotLevel::None),
        helper,
        BotAccount::new("u-sam", "sam", BotLevel::None),
    ]
}

impl State {
    /// Whether saved session `id` answered in a channel that has another
    /// session now, or none.
    pub(super) fn left_channel(&self, id: &str, session: &FakeSession) -> bool {
        let now = self.bot.now();
        let mut channels = (now.iter())
            .filter_map(|bot| bot.discord.as_ref())
            .flat_map(|discord| &discord.channels);
        let is_now = |channel: &BotChannel| {
            let now = channel.session.as_ref();
            now.is_some_and(|now| now.as_str() == id)
        };
        session.bot_channel.is_some() && !channels.any(is_now)
    }

    /// The session of the bot's private chat, saved now if there is none.
    pub(super) fn open_bot_chat(&mut self) -> Result<BotOpenResponse, RpcError> {
        let mut bot = self.bot.bot()?;
        let folder = self.host.rho_home.join("bot");
        if let Some(chat) = bot.chat {
            return Ok(BotOpenResponse::new(chat, folder));
        }
        let date = self.next_date();
        let id = SessionId::new(format!("bot-{date}"));
        let session = FakeSession::new(&folder.to_string_lossy(), Some(&bot.name), date);
        self.sessions.insert(id.as_str().to_owned(), session);
        bot.chat = Some(id.clone());
        self.bot.set(Some(bot));
        Ok(BotOpenResponse::new(id, folder))
    }

    /// The session that answers in `channel`, saved now if there is none.
    fn open_bot_channel(&mut self, channel: &str) -> Result<SessionId, RpcError> {
        let date = self.next_date();
        let (id, session) = self.bot.change(channel, |channel| {
            let opened = channel.session.is_none();
            let id = channel
                .session
                .get_or_insert_with(|| SessionId::new(format!("bot-{date}")))
                .clone();
            let session = opened.then(|| {
                let mut session = FakeSession::new(
                    &channel.folder.to_string_lossy(),
                    Some(&format!("#{}", channel.name)),
                    date,
                );
                session.bot_channel = Some(channel.id.clone());
                session
            });
            Ok((id, session))
        })?;
        if let Some(session) = session {
            self.sessions.insert(id.as_str().to_owned(), session);
        }
        Ok(id)
    }
}

impl Fake {
    /// Waits while a test holds [`Answers::BotCalls`].
    async fn bot_call(&self) -> Result<(), RpcError> {
        let wait = self.lock().answer_holds.of(Answers::BotCalls).arrive();
        released(wait).await
    }
}

impl BotService for Fake {
    async fn get(&self, _: BotGetParams) -> Result<BotWatch, RpcError> {
        self.bot_call().await?;
        let state = self.lock();
        match state.bot.methods {
            BotMethods::Served | BotMethods::Alone => {
                Ok(BotWatch::new(state.bot.state.subscribe()))
            }
            BotMethods::Refused => Err(failed("The bot's file can't be read.")),
            BotMethods::Missing => Err(RpcError::new(
                ErrorCode::MethodNotFound,
                "this daemon keeps no bot",
            )),
        }
    }

    async fn add(&self, params: BotAddParams) -> Result<BotState, RpcError> {
        self.bot_call().await?;
        let state = self.lock();
        if state.bot.now().is_some() {
            return Err(failed("This machine has a bot."));
        }
        let bot = Some(Bot::new(params.name, params.face, None, None));
        state.bot.set(bot.clone());
        Ok(BotState::new(bot, None))
    }

    async fn set(&self, params: BotSetParams) -> Result<BotSetResponse, RpcError> {
        self.bot_call().await?;
        let state = self.lock();
        let mut bot = state.bot.bot()?;
        bot.name = params.name.unwrap_or(bot.name);
        bot.face = params.face.unwrap_or(bot.face);
        state.bot.set(Some(bot));
        Ok(BotSetResponse::default())
    }

    async fn open(&self, _: BotOpenParams) -> Result<BotOpenResponse, RpcError> {
        self.bot_call().await?;
        self.lock().open_bot_chat()
    }

    async fn add_discord(&self, params: BotDiscordAddParams) -> Result<BotState, RpcError> {
        self.bot_call().await?;
        if params.token.expose() == REFUSED_BOT_TOKEN {
            return Err(failed("Discord refused this token."));
        }
        let state = self.lock();
        let mut bot = state.bot.bot()?;
        let discord = bot.discord.get_or_insert_with(|| {
            let invite = "https://discord.com/oauth2/authorize?client_id=app-1";
            let mut discord = BotDiscord::new("app-1", "matt", invite);
            discord.servers = vec![server()];
            discord
        });
        discord.connection = BotConnection::Connected;
        state.bot.set(Some(bot.clone()));
        Ok(BotState::new(Some(bot), None))
    }

    async fn removal(&self, params: BotRemovalParams) -> Result<BotRemoval, RpcError> {
        self.bot_call().await?;
        let bot = self.lock().bot.bot()?;
        let goes = |channel: &&BotChannel| match &params.part {
            BotPart::Channel { channel: id } => channel.id == *id,
            _ => true,
        };
        let channels = bot.discord.iter().flat_map(|discord| &discord.channels);
        let talks = channels.filter(goes);
        let talks = talks.filter(|channel| channel.session.is_some());
        let talks = talks.map(|_| 1).sum();
        let files = BOT_FILES.map(str::to_owned).to_vec();
        let count = files.iter().map(|_| 1).sum();
        let whole = params.part == BotPart::Whole;
        let token = whole && bot.discord.is_some();
        Ok(BotRemoval::new(whole, talks, whole, token, files, count))
    }

    async fn remove(&self, _: BotRemoveParams) -> Result<BotChangeResponse, RpcError> {
        self.bot_call().await?;
        let state = self.lock();
        state.bot.bot()?;
        state.bot.set(None);
        Ok(BotChangeResponse::default())
    }

    async fn channels(&self, _: BotChannelsParams) -> Result<BotChannelsResponse, RpcError> {
        self.bot_call().await?;
        self.lock().bot.change_discord(|_| Ok(()))?;
        let visible = CHANNELS.map(|(id, name)| BotVisibleChannel::new(id, name, server()));
        Ok(BotChannelsResponse::new(visible.into()))
    }

    async fn add_channel(&self, params: BotChannelParams) -> Result<BotChangeResponse, RpcError> {
        self.bot_call().await?;
        let state = self.lock();
        let (id, name) = CHANNELS
            .into_iter()
            .find(|(id, _)| *id == params.channel)
            .ok_or_else(|| failed("The bot can't see this channel."))?;
        let folder = state.host.rho_home.join("bot").join(name);
        state.bot.change_discord(|discord| {
            if discord.channels.iter().all(|channel| channel.id != id) {
                let mut channel = BotChannel::new(id, name, server(), folder);
                channel.accounts = vec![owner()];
                discord.channels.push(channel);
                discord.channels.sort_by(|a, b| a.name.cmp(&b.name));
            }
            Ok(())
        })?;
        Ok(BotChangeResponse::default())
    }

    async fn open_channel(
        &self,
        params: BotChannelParams,
    ) -> Result<BotChannelOpenResponse, RpcError> {
        self.bot_call().await?;
        let session = self.lock().open_bot_channel(&params.channel)?;
        Ok(BotChannelOpenResponse::new(session))
    }

    async fn remove_channel(
        &self,
        params: BotChannelParams,
    ) -> Result<BotChangeResponse, RpcError> {
        self.bot_call().await?;
        self.lock().bot.change_discord(|discord| {
            let channels = &mut discord.channels;
            channels.retain(|channel| channel.id != params.channel);
            Ok(())
        })?;
        Ok(BotChangeResponse::default())
    }

    async fn writers(
        &self,
        params: BotChannelParams,
    ) -> Result<BotChannelWritersResponse, RpcError> {
        self.bot_call().await?;
        let mut accounts =
            (self.lock().bot).change(&params.channel, |channel| Ok(channel.accounts.clone()))?;
        for writer in writers() {
            if accounts.iter().all(|account| account.id != writer.id) {
                accounts.push(writer);
            }
        }
        Ok(BotChannelWritersResponse::new(accounts))
    }

    /// As rho does, has another session answer once someone new has a
    /// level.
    async fn set_level(
        &self,
        params: BotChannelLevelParams,
    ) -> Result<BotChangeResponse, RpcError> {
        self.bot_call().await?;
        let state = self.lock();
        state.bot.change(&params.channel, |channel| {
            let accounts = &mut channel.accounts;
            let known = accounts.iter().position(|has| has.id == params.account);
            match known {
                Some(ix) if accounts[ix].owner => {
                    return Err(failed("The owner's level can't be changed."));
                }
                Some(ix) if params.level == BotLevel::None => {
                    accounts.remove(ix);
                }
                Some(ix) => accounts[ix].level = params.level,
                None => {
                    let mut writer = writers()
                        .into_iter()
                        .find(|writer| writer.id == params.account)
                        .ok_or_else(|| failed("Nobody of this id wrote here."))?;
                    writer.level = params.level;
                    accounts.push(writer);
                    channel.session = None;
                }
            }
            Ok(())
        })?;
        Ok(BotChangeResponse::default())
    }

    async fn set_can_read(
        &self,
        params: BotChannelCanReadParams,
    ) -> Result<BotChangeResponse, RpcError> {
        self.bot_call().await?;
        let state = self.lock();
        state.bot.change(&params.channel, |channel| {
            channel.can_read.retain(|folder| {
                let on = folder.machine.as_ref().map(|machine| &machine.id);
                folder.path != params.path || on != params.machine.as_ref()
            });
            if params.allowed {
                let folder = BotFolder::new(params.path.clone(), None);
                channel.can_read.push(match params.machine.clone() {
                    Some(machine) => folder.on(DaemonIdentity::new(machine, "workstation")),
                    None => folder,
                });
            }
            Ok(())
        })?;
        Ok(BotChangeResponse::default())
    }
}

impl FakeDaemon {
    /// Has the work the bot's person lets it start fail for `why`, or start
    /// again.
    pub fn fail_work(&self, why: Option<&'static str>) {
        self.service.lock().bot.work_fails = why;
    }

    /// The machine's bot, as it is now.
    pub fn bot(&self) -> Option<Bot> {
        self.service.lock().bot.now()
    }

    /// Has the bot's private chat be session `id`, as a test saved it.
    pub fn set_bot_chat(&self, id: &str) {
        self.edit_bot(|bot| {
            if let Some(bot) = bot {
                bot.chat = Some(SessionId::new(id));
            }
        });
    }

    /// Something removed of the bot can't be deleted yet for the reason
    /// `why`, or is at last.
    pub fn hold_bot_removal(&self, why: Option<&str>) {
        let state = self.service.lock();
        let held = BotState::new(state.bot.now(), why.map(str::to_owned));
        state.bot.state.send_replace(Arc::new(held));
    }

    /// Changes the bot, as Discord or another client does.
    pub fn edit_bot(&self, edit: impl FnOnce(&mut Option<Bot>)) {
        let state = self.service.lock();
        let mut bot = state.bot.now();
        edit(&mut bot);
        state.bot.set(bot);
    }
}
